-- Repairs after the first outside audit. See CONTRACT: waiting for the provider of the models, and the text of the templates.

-- Until when the provider of the models said that it takes no more requests.
ALTER TABLE jobs ADD COLUMN provider_until timestamptz;

-- The closings said that the statement had been read back, before anybody had done that and also when nobody did. Whether and
-- how it was read back is printed from the record of the read-back. This gives such a text its new wording, others stay.
CREATE FUNCTION neutral_closing(closing text) RETURNS text LANGUAGE sql IMMUTABLE AS $$
  SELECT CASE btrim(closing)
    WHEN 'This statement has been read back to me in a language I understand. I was invited to correct it, and it is a true record of what I said.'
      THEN 'I understand that this statement is to be read back to me in a language I understand and that I may correct it before I sign. By signing I confirm that it is a true record of what I said.'
    WHEN 'Pernyataan ini telah dibacakan semula kepada saya dalam bahasa yang saya fahami. Saya telah diberi peluang membetulkannya dan ia adalah rekod yang benar tentang apa yang saya katakan.'
      THEN 'Saya faham bahawa pernyataan ini perlu dibacakan semula kepada saya dalam bahasa yang saya fahami dan bahawa saya boleh membetulkannya sebelum menandatanganinya. Dengan menandatangani, saya mengesahkan bahawa ia adalah rekod yang benar tentang apa yang saya katakan.'
    WHEN 'This record has been read back and agreed by those present.'
      THEN 'Those who sign below confirm that this is a true record of the interview. When and how it was read back is stated with the signatures.'
    WHEN 'Rekod ini telah dibacakan semula dan dipersetujui oleh mereka yang hadir.'
      THEN 'Mereka yang menandatangani di bawah mengesahkan bahawa ini ialah rekod temu bual yang benar. Masa dan cara ia dibacakan semula dinyatakan bersama tandatangan.'
    ELSE closing END
$$;
CREATE FUNCTION neutral_template(template jsonb) RETURNS jsonb LANGUAGE sql IMMUTABLE AS $$
  SELECT CASE WHEN jsonb_typeof(template -> 'closing') = 'string'
    THEN jsonb_set(template, '{closing}', to_jsonb(neutral_closing(template ->> 'closing'))) ELSE template END
$$;

-- As in 0005: forced row-level security binds this role too.
SELECT set_config('app.platform', 'on', true), set_config('app.departments', coalesce((SELECT string_agg(id::text, ',') FROM departments), ''), true);
-- Nobody may change the built-in templates, so the rule rests while this migration does.
ALTER TABLE templates NO FORCE ROW LEVEL SECURITY;
UPDATE templates SET closing = neutral_closing(closing) WHERE closing IS DISTINCT FROM neutral_closing(closing);
ALTER TABLE templates FORCE ROW LEVEL SECURITY;
-- What was read back or signed stays word for word. Sent back, it gets the new text with its next version.
UPDATE statements SET template = neutral_template(template) WHERE status IN ('draft', 'in_review') AND template IS DISTINCT FROM neutral_template(template);
