import { useState } from 'react';
import { post } from '../lib/api';
import { useT } from '../lib/i18n';
import { useAction } from '../lib/query';
import type { ExportFormat, Item } from '../lib/types';
import { useDepartments } from './ai';
import { AreaField, Button, Check, ErrorNote, SelectField, TextField, toast } from './kit';
import { ExportJob, useExport } from './export';

const kinds = ['name', 'mykad', 'passport', 'phone', 'email', 'account', 'plate'];
export function useKinds() {
  const t = useT();
  return new Map(kinds.map((k, i) => [k, [t('Name','Nama'), 'MyKad', t('Passport','Pasport'), t('Phone','Telefon'), t('Email','E-mel'), t('Account','Akaun'), t('Plate','Plat')][i]!]));
}

export function Protection() {
  const t = useT();
  return <>
    <p>{t('Names, MyKad and passport numbers, phone numbers, email addresses, accounts, cards and plates are replaced by codes before text goes to the AI. Places, organisations, dates and amounts stay.', 'Nama, nombor MyKad dan pasport, telefon, e-mel, akaun, kad dan plat diganti dengan kod sebelum teks dihantar kepada AI. Tempat, organisasi, tarikh dan jumlah kekal.')}</p>
    <p>{t('Sound, scans and pictures cannot be masked, nor can the vocabulary sent with sound. For sensitive material use the classification limit.', 'Audio, imbasan dan gambar tidak boleh disamarkan, begitu juga kosa kata bersama audio. Gunakan had pengelasan untuk bahan sensitif.')}</p>
    <details className="again"><summary>{t('How reliable is this?', 'Sejauh mana ini boleh dipercayai?')}</summary><p>{t('A name can be missed. In our own test, out of 30 names in each group, 30 were found exactly in Malay, English and mixed speech, 28 in Chinese and 29 in Tamil. All 200 MyKad, phone, email and card examples were found, and 2 of 200 ordinary lines were changed. Real recordings are harder.', 'Nama boleh terlepas. Dalam ujian kami sendiri, daripada 30 nama bagi setiap kumpulan, 30 ditemui dengan tepat dalam bahasa Melayu, bahasa Inggeris dan pertuturan bercampur, 28 dalam bahasa Cina dan 29 dalam bahasa Tamil. Semua 200 contoh MyKad, telefon, e-mel dan kad ditemui, dan 2 daripada 200 baris biasa berubah. Rakaman sebenar lebih sukar.')}</p></details>
  </>;
}

interface List { version: string; enabled: boolean; values: {value:string; kind:string; count:number; code:string}[]; preview:string[] }

export function Masks({item}:{item:Item}) {
  const t = useT(), labels = useKinds();
  const department = useDepartments().data?.items.find(d => d.id === item.department_id);
  const [list,setList] = useState<List|null>(null), [word,setWord] = useState(''), [kind,setKind] = useState('name');
  const [translation,setTranslation] = useState(''), [hide,setHide] = useState(kinds);
  const [format,setFormat] = useState<ExportFormat>('pdf');
  const load = useAction(async (value?:string, kind?:string) => {
    const next = await post<List>('/items/'+item.id+'/masks',{expected_version:item.transcript_version,version:list?.version,value,kind,rendition_id:translation||null});
    setList(next); setWord('');
  });
  const copy = useExport(item.id,{redacted:true,mask_version:list?.version,kinds:hide,rendition_id:translation||undefined});
  const enabled = list?.enabled ?? department?.settings.mask_before_ai ?? (department ? true : null);
  return <details className="panel again"><summary>{t('What the AI sees','Apa yang AI lihat')}</summary>
    <div className="form">
      <strong>{enabled === null ? t('Setting unavailable','Tetapan tidak tersedia') : enabled ? t('Text masking is on','Penyamaran teks aktif') : t('Text masking is off. Only redacted copies use this list.','Penyamaran teks tidak aktif. Hanya salinan disunting menggunakan senarai ini.')}</strong>
      <Protection />
      {item.my_role !== 'viewer' && <>
        <SelectField label={t('Include a translation','Sertakan terjemahan')} value={translation} onChange={e=>{setTranslation(e.target.value);setList(null);}} disabled={load.busy}>
          <option value="">{t('Transcript only','Transkrip sahaja')}</option>
          {item.renditions.filter(r=>r.kind==='translation' && r.status==='done' && !r.stale && !r.earlier).map(r=><option key={r.id} value={r.id}>{r.language}</option>)}
        </SelectField>
        <div><Button busy={load.busy} onClick={()=>void load.run()}>{t('Review the list','Semak senarai')}</Button></div><ErrorNote error={load.error}/>
        {list && <>
          <ul className="mask-list">{list.values.filter(v=>v.kind!=='literal').map(v=><li key={v.code}><span><bdi>{v.value}</bdi> <small>{labels.get(v.kind)}, {v.count}×</small></span><Button small busy={load.busy} onClick={()=>void load.run(v.value)}>{t('Do not mask this','Jangan samarkan ini')}</Button></li>)}</ul>
          <TextField autoComplete="off" spellCheck={false} label={t('Mask this too','Samarkan ini juga')} value={word} onChange={e=>setWord(e.target.value)}/>
          <SelectField label={t('Kind','Jenis')} value={kind} onChange={e=>setKind(e.target.value)}>{kinds.map(k=><option key={k} value={k}>{labels.get(k)}</option>)}</SelectField>
          <div><Button busy={load.busy} disabled={!word.trim()} onClick={()=>void load.run(word,kind)}>{t('Add to list','Tambah ke senarai')}</Button></div>
          <details className="again"><summary>{t('Preview with masking','Pratonton dengan penyamaran')}</summary>{list.preview.map((s,i)=><p dir="auto" key={i}>{s}</p>)}</details>
          <fieldset><legend>{t('Hide in a redacted copy','Sembunyikan dalam salinan disunting')}</legend>
            {kinds.map(k=><Check key={k} label={labels.get(k)} checked={hide.includes(k)} onChange={e=>setHide(e.target.checked?[...hide,k]:hide.filter(x=>x!==k))}/>)}
          </fieldset>
          <p>{t('Check for missed names. No certificate or signature. Unavailable for evidence packs, section 90A, statements, originals, translated files and pictures.', 'Semak nama yang terlepas. Tiada sijil atau tandatangan. Tidak tersedia untuk pek bukti, seksyen 90A, pernyataan, fail asal, fail terjemahan dan gambar.')}</p>
          <SelectField label={t('File format','Format fail')} value={format} onChange={e=>setFormat(e.target.value as ExportFormat)}>{['pdf','docx','txt','json',...(['audio','video'].includes(item.kind)||['application/x-subrip','text/vtt'].includes(item.mime)?['srt','vtt']:[])].map(f=><option key={f} value={f}>{f.toUpperCase()}</option>)}</SelectField>
          <div><Button disabled={!hide.length||load.busy} busy={copy.make.busy} onClick={()=>void copy.make.run(format)}>{t('Make a redacted copy','Buat salinan disunting')}</Button></div>
          <ErrorNote error={copy.make.error}/>{copy.jobId && <ExportJob id={copy.jobId} again={undefined} busy={copy.make.busy}/>}
        </>}
      </>}
    </div></details>;
}

interface Rules { always:Record<string,string>; never:string[]; patterns:Record<string,string> }
export function MaskRules({id}:{id:string}) {
  const t = useT(), labels=useKinds();
  const [rules,setRules]=useState<Rules|null>(null), [sample,setSample]=useState(''), [preview,setPreview]=useState('');
  const [mode,setMode]=useState<keyof Rules>('always'), [word,setWord]=useState(''), [kind,setKind]=useState('name');
  const run=useAction(async (trial:boolean)=>{
    const result=await post<{rules:Rules;preview:string}>('/departments/'+id+'/mask-rules',{rules:rules??undefined,sample:trial?sample:undefined});
    setRules(result.rules); setPreview(result.preview);
    if (rules && !trial) toast(t('Masking rules saved', 'Peraturan penyamaran disimpan'));
  });
  function change(value:string,remove:boolean){
    if(!rules)return;
    const next=structuredClone(rules);
    if(mode==='never')next.never=remove?next.never.filter(v=>v!==value):[...next.never,value];
    else if(remove)delete next[mode][value];
    else next[mode][value]=kind;
    setRules(next); setWord(''); setPreview('');
  }
  return <details className="again"><summary>{t('Masking rules','Peraturan penyamaran')}</summary><div className="form">
    <Protection/>
    {rules && <>
      <SelectField label={t('Rule','Peraturan')} value={mode} onChange={e=>setMode(e.target.value as keyof Rules)}><option value="always">{t('Always mask','Sentiasa samarkan')}</option><option value="never">{t('Never mask','Jangan samarkan')}</option><option value="patterns">{t('Pattern','Pola')}</option></SelectField>
      <ul className="mask-list">{(mode==='never'?rules.never:Object.keys(rules[mode])).map(v=><li key={v}><span><bdi>{v}</bdi> {mode!=='never'&&<small>{labels.get(rules[mode][v]!)}</small>}</span><Button small onClick={()=>change(v,true)}>{t('Remove','Buang')}</Button></li>)}</ul>
      <TextField autoComplete="off" spellCheck={false} label={t('Word or pattern','Perkataan atau pola')} value={word} onChange={e=>setWord(e.target.value)}/>
      {mode!=='never' && <SelectField label={t('Kind','Jenis')} value={kind} onChange={e=>setKind(e.target.value)}>{kinds.map(k=><option key={k} value={k}>{labels.get(k)}</option>)}</SelectField>}
      <div><Button disabled={!word.trim()} onClick={()=>change(word,false)}>{t('Add rule','Tambah peraturan')}</Button></div>
      <AreaField autoComplete="off" spellCheck={false} label={t('Try it','Cuba')} value={sample} onChange={e=>{setSample(e.target.value); setPreview('');}}/>
      <div><Button busy={run.busy} onClick={()=>void run.run(true)}>{t('Show masked text','Tunjukkan teks tersamar')}</Button></div><output>{preview}</output>
    </>}
    <div><Button busy={run.busy} onClick={()=>void run.run(false)}>{rules?t('Save masking rules','Simpan peraturan penyamaran'):t('Read rules','Baca peraturan')}</Button></div><ErrorNote error={run.error}/>
  </div></details>;
}
