-- Reports name items by their title. When an item is disposed of, the files that hold its title go too.
ALTER TABLE report_runs ADD COLUMN named_items uuid[] NOT NULL DEFAULT '{}';
CREATE INDEX report_runs_named ON report_runs USING gin (named_items);
