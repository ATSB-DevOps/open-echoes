-- How many words the models still disagreed on when a person certified the text anyway. See CONTRACT section 20.
-- Null for certificates from before they were counted.
ALTER TABLE certifications ADD COLUMN open_marks int CHECK (open_marks >= 0);
