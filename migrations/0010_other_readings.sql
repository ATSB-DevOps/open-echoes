-- Which form of the transcript a certificate covers. Null: form 1, from before the other readings were part of it. See CONTRACT section 25.
ALTER TABLE certifications ADD COLUMN transcript_format smallint;
