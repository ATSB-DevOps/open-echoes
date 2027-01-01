-- The pass of the transcript that a translation, summary, extraction or translated file was made from. Null: not known.
ALTER TABLE renditions ADD COLUMN pass int;

-- As in 0019: forced row-level security binds this role too. Without this the next statement would find nothing.
SELECT set_config('app.platform', 'on', true), set_config('app.departments', coalesce((SELECT string_agg(id::text, ',') FROM departments), ''), true);
-- Certain are those of a file that was read once, those of the present text, and translations by their lines.
UPDATE renditions r SET pass = CASE WHEN i.generation = 1 OR r.source_version = i.text_version THEN i.generation
    ELSE (SELECT max(s.generation) FROM rendition_segments l JOIN segments s ON s.id = l.segment_id WHERE l.rendition_id = r.id) END
  FROM items i WHERE i.id = r.item_id;
