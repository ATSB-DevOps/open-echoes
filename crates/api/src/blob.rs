//! Encrypted files. Each file is a run of 1 MiB chunks, each sealed with its own nonce and bound to
//! the blob id, its position and whether it is the last one. Ranges need only their own chunks, and
//! a file that was cut short does not open.

use crate::crypto::{DataKey, hex, place};
use crate::error::{AppError, Result};
use crate::keys;
use crate::state::AppState;
use anyhow::anyhow;
use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tokio::fs::{self, File};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, SeekFrom};
use uuid::Uuid;

pub const CHUNK: usize = 1024 * 1024;
const OVERHEAD: u64 = 28;

#[derive(Clone)]
pub struct BlobStore {
    root: PathBuf,
    tried: Arc<tokio::sync::Mutex<Option<(Instant, bool)>>>,
    /// A write that never came back, as on a network folder that is gone. No second one is sent after it.
    stuck: Arc<AtomicBool>,
}
/// So long one trial write speaks for the folder. Anybody can ask whether Echoes is ready, and must not keep the disk busy.
const TRIED: Duration = Duration::from_secs(10);
const TRIAL_LIMIT: Duration = Duration::from_secs(3);

fn aad(blob: Uuid, index: u64, last: bool) -> Vec<u8> {
    format!("echoes:blob:v1|{blob}|{index}|{}", last as u8).into_bytes()
}
fn chunk_count(size: u64) -> u64 {
    size.div_ceil(CHUNK as u64).max(1)
}

impl BlobStore {
    pub async fn open(data_dir: &std::path::Path) -> Result<Self> {
        let root = data_dir.join("blobs");
        fs::create_dir_all(root.join("tmp")).await?;
        Ok(Self { root, tried: Default::default(), stuck: Default::default() })
    }
    /// Whether a small file can be written, reaches the disk and can be removed again.
    pub async fn writable(&self) -> bool {
        let mut tried = self.tried.lock().await;
        if let Some((at, fine)) = *tried
            && at.elapsed() < TRIED
        {
            return fine;
        }
        let fine = !self.stuck.swap(true, Ordering::SeqCst) && {
            // Named like any unfinished file, so that `sweep` removes one that a crash left behind.
            let (path, stuck) = (self.root.join("tmp").join(Uuid::new_v4().simple().to_string()), self.stuck.clone());
            let trial = tokio::task::spawn_blocking(move || {
                let written = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).and_then(|mut f| {
                    std::io::Write::write_all(&mut f, &[0u8; 4096])?;
                    f.sync_all()
                });
                let removed = std::fs::remove_file(&path);
                stuck.store(false, Ordering::SeqCst);
                written.and(removed)
            });
            match tokio::time::timeout(TRIAL_LIMIT, trial).await {
                Ok(Ok(Ok(()))) => true,
                Ok(Ok(Err(error))) => {
                    tracing::error!(%error, "the storage folder cannot be written");
                    false
                }
                _ => {
                    tracing::error!("the storage folder does not answer");
                    false
                }
            }
        };
        *tried = Some((Instant::now(), fine));
        fine
    }
    /// The next question is answered by a new trial.
    pub async fn forget_trial(&self) {
        *self.tried.lock().await = None;
    }
    pub fn root(&self) -> &std::path::Path {
        &self.root
    }
    pub fn path(&self, id: Uuid) -> PathBuf {
        let name = id.simple().to_string();
        self.root.join(&name[..2]).join(name)
    }
    /// False when the file is still there.
    pub async fn remove(&self, id: Uuid) -> bool {
        match fs::remove_file(self.path(id)).await {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                tracing::warn!(blob = %id, %error, "could not remove an encrypted file");
                false
            }
            _ => true,
        }
    }
    pub async fn writer(&self) -> Result<BlobWriter> {
        self.writer_as(Uuid::new_v4()).await
    }
    /// Writes under an id chosen earlier. A leftover from an interrupted attempt is replaced.
    pub async fn writer_as(&self, id: Uuid) -> Result<BlobWriter> {
        let tmp = self.root.join("tmp").join(id.simple().to_string());
        let file = fs::OpenOptions::new().write(true).create(true).truncate(true).open(&tmp).await?;
        Ok(BlobWriter {
            id,
            key: DataKey::random(),
            file: Some(file),
            tmp: Some(tmp),
            target: self.path(id),
            pending: Vec::with_capacity(CHUNK),
            index: 0,
            size: 0,
            sha: Sha256::new(),
        })
    }

    /// Streams plaintext bytes `start..end` of a blob.
    pub fn read(
        &self,
        id: Uuid,
        key: DataKey,
        size: u64,
        start: u64,
        end: u64,
    ) -> impl Stream<Item = std::io::Result<Bytes>> + Send + 'static {
        let path = self.path(id);
        let damaged = move || std::io::Error::other(format!("encrypted file {id} is damaged or incomplete"));
        async_stream::try_stream! {
            let mut file = File::open(&path).await?;
            let chunks = chunk_count(size);
            if file.metadata().await?.len() != size + chunks * OVERHEAD {
                Err(damaged())?;
            }
            if start < end {
                let (first, last) = (start / CHUNK as u64, (end - 1) / CHUNK as u64);
                file.seek(SeekFrom::Start(first * (CHUNK as u64 + OVERHEAD))).await?;
                for index in first..=last {
                    let is_last = index + 1 == chunks;
                    let plain_len = if is_last { size - index * CHUNK as u64 } else { CHUNK as u64 };
                    let mut sealed = vec![0u8; (plain_len + OVERHEAD) as usize];
                    file.read_exact(&mut sealed).await?;
                    let plain = key.open_raw(&sealed, &aad(id, index, is_last)).map_err(|_| damaged())?;
                    let base = index * CHUNK as u64;
                    let from = start.saturating_sub(base) as usize;
                    let to = ((end - base).min(plain_len)) as usize;
                    yield Bytes::from(plain).slice(from..to);
                }
            } else if size == 0 {
                let mut sealed = Vec::new();
                file.read_to_end(&mut sealed).await?;
                key.open_raw(&sealed, &aad(id, 0, true)).map_err(|_| damaged())?;
            }
        }
    }
}

pub struct BlobWriter {
    pub id: Uuid,
    pub key: DataKey,
    file: Option<File>,
    tmp: Option<PathBuf>,
    target: PathBuf,
    pending: Vec<u8>,
    index: u64,
    size: u64,
    sha: Sha256,
}

/// A finished file. Removed on drop as long as no database row was written for it. From then on it stays, even if the
/// transaction fails: the answer to a commit can be lost, and then nobody here knows whether the row exists.
/// `sweep` removes files that turn out to have none.
pub struct NewBlob {
    pub id: Uuid,
    pub key: DataKey,
    pub size: u64,
    pub sha256: String,
    path: PathBuf,
    named: AtomicBool,
}
impl NewBlob {
    pub fn stream(&self, state: &AppState) -> impl Stream<Item = std::io::Result<Bytes>> + Send + 'static {
        state.blobs.read(self.id, self.key.clone(), self.size, 0, self.size)
    }
}
impl Drop for NewBlob {
    fn drop(&mut self) {
        if !self.named.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl BlobWriter {
    pub fn size(&self) -> u64 {
        self.size
    }
    pub async fn write(&mut self, mut data: &[u8]) -> Result<()> {
        self.sha.update(data);
        self.size += data.len() as u64;
        while !data.is_empty() {
            // A full chunk is only written once more data follows, so the last one is always marked.
            if self.pending.len() == CHUNK {
                self.flush(false).await?;
            }
            let take = (CHUNK - self.pending.len()).min(data.len());
            self.pending.extend_from_slice(&data[..take]);
            data = &data[take..];
        }
        Ok(())
    }
    async fn flush(&mut self, last: bool) -> Result<()> {
        let sealed = self.key.seal_raw(&self.pending, &aad(self.id, self.index, last))?;
        self.pending.clear();
        self.index += 1;
        self.file.as_mut().ok_or_else(|| anyhow!("blob writer is closed"))?.write_all(&sealed).await?;
        Ok(())
    }
    pub async fn finish(mut self) -> Result<NewBlob> {
        self.flush(true).await?;
        let mut file = self.file.take().ok_or_else(|| anyhow!("blob writer is closed"))?;
        file.flush().await?;
        file.sync_all().await?;
        let parent = self.target.parent().ok_or_else(|| anyhow!("blob path has no folder"))?.to_owned();
        fs::create_dir_all(&parent).await?;
        let tmp = self.tmp.take().ok_or_else(|| anyhow!("blob writer is closed"))?;
        fs::rename(&tmp, &self.target).await?;
        File::open(&parent).await?.sync_all().await?;
        Ok(NewBlob {
            id: self.id,
            key: self.key.clone(),
            size: self.size,
            sha256: hex(&std::mem::take(&mut self.sha).finalize()),
            path: self.target.clone(),
            named: AtomicBool::new(false),
        })
    }
}
impl Drop for BlobWriter {
    fn drop(&mut self) {
        if let Some(tmp) = self.tmp.take() {
            let _ = std::fs::remove_file(tmp);
        }
    }
}

/// Where a blob belongs. Its key is wrapped by the item key, else the department key, else the platform key.
#[derive(Clone, Copy)]
pub struct Owner {
    pub department: Option<Uuid>,
    pub item: Option<Uuid>,
    pub job: Option<Uuid>,
}

async fn parent_key(conn: &mut PgConnection, state: &AppState, department: Option<Uuid>, item: Option<Uuid>) -> Result<DataKey> {
    match (department, item) {
        (Some(d), Some(i)) => keys::item(conn, state, d, i).await,
        (Some(d), None) => keys::department(conn, state, d).await,
        _ => Ok(state.master.platform.clone()),
    }
}

pub async fn insert(
    conn: &mut PgConnection,
    state: &AppState,
    owner: Owner,
    blob: &NewBlob,
    kind: &str,
    name: &str,
    mime: &str,
) -> Result<()> {
    let parent = parent_key(conn, state, owner.department, owner.item).await?;
    blob.named.store(true, Ordering::Relaxed);
    let row = blob.id.to_string();
    sqlx::query(
        "INSERT INTO blobs (id, department_id, item_id, job_id, kind, wrapped_key, name_sealed, mime, size, sha256)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
    )
    .bind(blob.id)
    .bind(owner.department)
    .bind(owner.item)
    .bind(owner.job)
    .bind(kind)
    .bind(parent.wrap(place("blobs", "wrapped_key", &row, owner.item), &blob.key)?)
    .bind(parent.seal_str(place("blobs", "name", &row, owner.item), name)?)
    .bind(mime)
    .bind(blob.size as i64)
    .bind(&blob.sha256)
    .execute(conn)
    .await?;
    Ok(())
}

/// A blob the caller has already been allowed to read.
#[derive(Clone)]
pub struct Handle {
    pub id: Uuid,
    pub kind: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub sha256: String,
    pub job_id: Option<Uuid>,
    key: DataKey,
}

#[derive(sqlx::FromRow)]
struct BlobRow {
    department_id: Option<Uuid>,
    item_id: Option<Uuid>,
    job_id: Option<Uuid>,
    kind: String,
    wrapped_key: Option<Vec<u8>>,
    name_sealed: Option<Vec<u8>>,
    mime: String,
    size: i64,
    sha256: String,
}

pub async fn load(conn: &mut PgConnection, state: &AppState, id: Uuid) -> Result<Handle> {
    let row: BlobRow = sqlx::query_as(
        "SELECT department_id, item_id, job_id, kind, wrapped_key, name_sealed, mime, size, sha256
         FROM blobs WHERE id = $1 AND deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(AppError::not_found)?;
    let parent = parent_key(conn, state, row.department_id, row.item_id).await?;
    let text = id.to_string();
    let wrapped = row.wrapped_key.ok_or_else(AppError::not_found)?;
    Ok(Handle {
        id,
        kind: row.kind,
        name: parent.open_opt(place("blobs", "name", &text, row.item_id), row.name_sealed.as_deref())?.unwrap_or_default(),
        mime: row.mime,
        size: row.size as u64,
        sha256: row.sha256,
        job_id: row.job_id,
        key: parent.unwrap(place("blobs", "wrapped_key", &text, row.item_id), &wrapped)?,
    })
}

impl Handle {
    pub fn stream(&self, state: &AppState, start: u64, end: u64) -> impl Stream<Item = std::io::Result<Bytes>> + Send + 'static {
        state.blobs.read(self.id, self.key.clone(), self.size, start, end)
    }
    /// Reads a small blob into memory.
    pub async fn bytes(&self, state: &AppState, max: u64) -> Result<Vec<u8>> {
        if self.size > max {
            return Err(anyhow!("blob is larger than expected").into());
        }
        let mut out = Vec::with_capacity(self.size as usize);
        let mut stream = std::pin::pin!(self.stream(state, 0, self.size));
        while let Some(chunk) = stream.next().await {
            out.extend_from_slice(&chunk?);
        }
        Ok(out)
    }
}

/// Destroys the key at once, and the file as soon as no backup needs it. The row stays, without anything that could open the content.
pub async fn destroy(tx: &mut crate::db::Tx, id: Uuid) -> Result<()> {
    sqlx::query("UPDATE blobs SET wrapped_key = NULL, name_sealed = NULL, deleted_at = now() WHERE id = $1 AND deleted_at IS NULL")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    // On record in the same transaction, so that a crash before the file is gone does not leave it behind.
    sqlx::query("INSERT INTO blob_purges (blob_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(id).execute(&mut **tx).await?;
    tx.unlink_after_commit(id);
    Ok(())
}
/// Whether every file that an item ever had is gone from the disk, and those of the uploads and reports that went with it.
pub async fn removed(conn: &mut PgConnection, state: &AppState, department: Uuid, item: Uuid) -> Result<bool> {
    let waiting: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM blob_purges p LEFT JOIN blobs b ON b.id = p.blob_id LEFT JOIN disposals d ON d.item_id = $1
           WHERE b.item_id = $1 OR (b.item_id IS NULL AND coalesce(b.department_id, $2) = $2 AND p.created_at <= d.created_at))",
    )
    .bind(item)
    .bind(department)
    .fetch_one(&mut *conn)
    .await?;
    if waiting {
        return Ok(false);
    }
    // The list is a table like others. The disk has the last word.
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM blobs WHERE item_id = $1").bind(item).fetch_all(conn).await?;
    for id in ids {
        if fs::try_exists(state.blobs.path(id)).await.unwrap_or(true) {
            return Ok(false);
        }
    }
    Ok(true)
}
/// True while deploy/backup.sh copies. Ask only after the transaction that let go of the files: a backup that begins later
/// does not name them any more. A hold from a time that has not come yet was written by a wrong clock and does not count.
async fn held(state: &AppState) -> Result<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM backup_holds WHERE until > now() AND created_at <= now() + interval '5 minutes')")
        .fetch_one(&state.db)
        .await?)
}
/// Removes files whose rows are gone. One that cannot be removed now stays on the list.
pub async fn remove_files(state: &AppState, ids: &[Uuid]) -> Result<()> {
    if ids.is_empty() || held(state).await? {
        return Ok(());
    }
    let mut gone = vec![];
    for id in ids {
        if state.blobs.remove(*id).await {
            gone.push(*id);
        }
    }
    sqlx::query("DELETE FROM blob_purges WHERE blob_id = ANY($1)").bind(&gone).execute(&state.db).await?;
    Ok(())
}
/// Finishes removals that were interrupted.
pub async fn purge(state: &AppState) -> Result<()> {
    let ids: Vec<Uuid> = sqlx::query_scalar("SELECT blob_id FROM blob_purges ORDER BY created_at LIMIT 10000").fetch_all(&state.db).await?;
    remove_files(state, &ids).await
}

const ORPHAN_AGE: Duration = Duration::from_secs(24 * 3600);
/// Removes files older than a day that no row names, and unfinished ones.
pub async fn sweep(state: &AppState) -> Result<()> {
    let mut old: Vec<Uuid> = vec![];
    let mut folders = fs::read_dir(state.blobs.root()).await?;
    while let Some(folder) = folders.next_entry().await? {
        if !folder.file_type().await?.is_dir() {
            continue;
        }
        let mut files = fs::read_dir(folder.path()).await?;
        while let Some(file) = files.next_entry().await? {
            let aged = file.metadata().await.ok().and_then(|m| m.modified().ok()?.elapsed().ok()).is_some_and(|age| age > ORPHAN_AGE);
            let Some(id) = file.file_name().to_str().and_then(|n| n.parse::<Uuid>().ok()).filter(|_| aged) else {
                continue;
            };
            if folder.file_name() == "tmp" {
                let _ = fs::remove_file(file.path()).await;
            } else {
                old.push(id);
            }
        }
    }
    for part in old.chunks(1000) {
        let mut tx = crate::db::Tx::system(state).await?;
        let named: Vec<Uuid> =
            sqlx::query_scalar("SELECT id FROM blobs WHERE id = ANY($1) AND deleted_at IS NULL").bind(part).fetch_all(&mut *tx).await?;
        drop(tx);
        if held(state).await? {
            return Ok(());
        }
        for id in part.iter().filter(|id| !named.contains(id)) {
            tracing::warn!(blob = %id, "removing a file that belongs to nothing");
            state.blobs.remove(*id).await;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn collect(s: impl Stream<Item = std::io::Result<Bytes>>) -> std::io::Result<Vec<u8>> {
        let mut out = vec![];
        let mut s = std::pin::pin!(s);
        while let Some(c) = s.next().await {
            out.extend_from_slice(&c?);
        }
        Ok(out)
    }

    #[tokio::test]
    async fn ranges_and_damage() {
        let dir = tempfile::tempdir().unwrap();
        let store = BlobStore::open(dir.path()).await.unwrap();
        for size in [0usize, 1, CHUNK - 1, CHUNK, CHUNK + 1, 3 * CHUNK] {
            let data: Vec<u8> = (0..size).map(|i| (i * 7 % 251) as u8).collect();
            let mut w = store.writer().await.unwrap();
            for part in data.chunks(700_001) {
                w.write(part).await.unwrap();
            }
            let blob = w.finish().await.unwrap();
            assert_eq!(blob.sha256, crate::crypto::sha256_hex(&data));
            let read = |a: usize, b: usize| store.read(blob.id, blob.key.clone(), size as u64, a as u64, b as u64);
            assert_eq!(collect(read(0, size)).await.unwrap(), data);
            if size > 10 {
                assert_eq!(collect(read(size - 10, size)).await.unwrap(), data[size - 10..]);
                assert_eq!(collect(read(3, size - 3)).await.unwrap(), data[3..size - 3]);
            }
        }
        // Cut at a chunk boundary, with the recorded size cut to match: the last-chunk mark is missing.
        let mut w = store.writer().await.unwrap();
        w.write(&vec![1u8; 2 * CHUNK]).await.unwrap();
        let blob = w.finish().await.unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(store.path(blob.id)).unwrap();
        file.set_len(CHUNK as u64 + OVERHEAD).unwrap();
        assert!(collect(store.read(blob.id, blob.key.clone(), 2 * CHUNK as u64, 0, 10)).await.is_err());
        assert!(collect(store.read(blob.id, blob.key.clone(), CHUNK as u64, 0, CHUNK as u64)).await.is_err());
    }

    #[tokio::test]
    async fn unfinished_files_are_removed() {
        let dir = tempfile::tempdir().unwrap();
        let store = BlobStore::open(dir.path()).await.unwrap();
        let mut w = store.writer().await.unwrap();
        w.write(b"abc").await.unwrap();
        drop(w);
        let mut w = store.writer().await.unwrap();
        w.write(b"abc").await.unwrap();
        let blob = w.finish().await.unwrap();
        let path = store.path(blob.id);
        assert!(path.exists());
        drop(blob);
        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(dir.path().join("blobs/tmp")).unwrap().count(), 0);
    }
}
