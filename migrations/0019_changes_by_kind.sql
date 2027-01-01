-- Two counters of their own for what a file can be older than: the words (their text, their division and which readings are
-- settled) and who speaks them. text_version stays the one that tells whether a summary would come out differently.
ALTER TABLE items ADD COLUMN words_version int NOT NULL DEFAULT 0, ADD COLUMN speakers_version int NOT NULL DEFAULT 0;

-- As in 0005 and 0015: forced row-level security binds this role too. Without this the next statement would find nothing.
SELECT set_config('app.platform', 'on', true), set_config('app.departments', coalesce((SELECT string_agg(id::text, ',') FROM departments), ''), true);
-- What was noted before was another comparison. Those files are "not known", rather than old for a reason that is not one.
UPDATE jobs SET made_from = NULL WHERE made_from IS NOT NULL;
