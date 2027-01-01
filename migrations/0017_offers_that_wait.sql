-- An offer of access whose account was opened with an invitation link that somebody else had seen waits for a second word.
ALTER TABLE access_offers ADD COLUMN waits_since timestamptz;
