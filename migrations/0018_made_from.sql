-- What a file was made from: a keyed digest of each part (transcript, corrections, title ...) as it was when the work was
-- handed out. Null for files from before. See CONTRACT, section 38.
ALTER TABLE jobs ADD COLUMN made_from jsonb;
