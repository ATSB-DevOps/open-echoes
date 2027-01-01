-- What the role of the running API may not do, and what schedules and signatures remember. See CONTRACT section 23.

-- The mark of a chain follows the newest entry of the log. When a chain has lost its end the mark keeps the higher number.
CREATE OR REPLACE FUNCTION guard_mark() RETURNS trigger LANGUAGE plpgsql AS
$$ DECLARE last_seq bigint; last_hash text; reached bigint := 0;
BEGIN
  IF TG_OP = 'UPDATE' THEN
    IF NEW.chain <> OLD.chain OR NEW.department_id IS DISTINCT FROM OLD.department_id OR NEW.entries < OLD.entries
       OR NEW.checkpoints NOT IN (OLD.checkpoints, OLD.checkpoints + 1) OR (OLD.problem IS NOT NULL AND NEW.problem IS DISTINCT FROM OLD.problem) THEN
      RAISE EXCEPTION 'audit marks only move forward' USING ERRCODE = 'EC001';
    END IF;
    IF NEW.entries = OLD.entries AND NEW.head_hash = OLD.head_hash THEN
      RETURN NEW;
    END IF;
    reached := OLD.entries;
  END IF;
  SELECT seq, entry_hash INTO last_seq, last_hash FROM audit_log WHERE chain = NEW.chain ORDER BY seq DESC LIMIT 1;
  IF last_seq IS NULL OR NEW.head_hash <> last_hash OR NEW.entries <> greatest(last_seq, reached) THEN
    RAISE EXCEPTION 'audit marks follow the newest entry' USING ERRCODE = 'EC001';
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER follows_log BEFORE INSERT ON audit_marks FOR EACH ROW EXECUTE FUNCTION guard_mark();

-- A certificate is taken back by a person who says why, after the item has stopped being certified.
CREATE OR REPLACE FUNCTION guard_certification() RETURNS trigger LANGUAGE plpgsql AS
$$ BEGIN
  IF OLD.reopened_at IS NOT NULL OR NEW.reopened_at IS NULL OR NEW.reopened_by IS NULL OR btrim(coalesce(NEW.reopen_reason, '')) = ''
     OR (to_jsonb(NEW) - 'reopened_by' - 'reopened_at' - 'reopen_reason') <> (to_jsonb(OLD) - 'reopened_by' - 'reopened_at' - 'reopen_reason') THEN
    RAISE EXCEPTION 'certifications is append-only' USING ERRCODE = 'EC001';
  END IF;
  IF EXISTS (SELECT 1 FROM items WHERE id = OLD.item_id AND status = 'certified') THEN
    RAISE EXCEPTION 'the item is still certified' USING ERRCODE = 'EC001';
  END IF;
  RETURN NEW;
END $$;
CREATE FUNCTION guard_certified() RETURNS trigger LANGUAGE plpgsql AS
$$ BEGIN
  IF TG_OP = 'UPDATE' AND OLD.status = 'certified' AND NEW.generation = OLD.generation AND NEW.transcript_version = OLD.transcript_version THEN
    RETURN NEW;
  END IF;
  IF NOT EXISTS (SELECT 1 FROM certifications WHERE item_id = NEW.id AND reopened_at IS NULL AND generation = NEW.generation
                   AND transcript_version = NEW.transcript_version) THEN
    RAISE EXCEPTION 'an item is certified only with a certificate' USING ERRCODE = 'EC001';
  END IF;
  RETURN NEW;
END $$;
CREATE TRIGGER certified_with_certificate BEFORE INSERT OR UPDATE ON items FOR EACH ROW WHEN (NEW.status = 'certified') EXECUTE FUNCTION guard_certified();

ALTER TABLE report_schedules ADD COLUMN last_run_at timestamptz, ADD COLUMN last_error text, ADD COLUMN retry_at timestamptz;
-- Null for signatures from before this was kept.
ALTER TABLE signatures ADD COLUMN handed_over boolean;
