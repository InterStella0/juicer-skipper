-- Reports now change skips by themselves, so people have to be counted. client_id proves
-- nothing, because anyone can make up as many as they like. sender is a code made from the
-- connection's address, the video and a secret: the same connection has another code on every
-- video, and the address cannot be read from it.
ALTER TABLE viewer_events ADD COLUMN sender uuid;
UPDATE viewer_events SET sender = client_id;
ALTER TABLE viewer_events ALTER COLUMN sender SET NOT NULL;

ALTER TABLE found_pauses ADD COLUMN sender uuid;
UPDATE found_pauses SET sender = client_id;
ALTER TABLE found_pauses ALTER COLUMN sender SET NOT NULL;

-- Reports from before this have no sender and are not counted.
ALTER TABLE reports
    ADD COLUMN sender uuid,
    -- Something was done about it, so it does not count towards the next change.
    ADD COLUMN used boolean NOT NULL DEFAULT false,
    DROP CONSTRAINT reports_problem_check,
    ADD CONSTRAINT reports_problem_check CHECK (problem IN ('wrong_skip', 'missed_pause',
        'bad_timing', 'starts_early', 'starts_late', 'ends_early', 'ends_late'));
CREATE INDEX reports_by_segment ON reports (segment_id) WHERE segment_id IS NOT NULL;

-- How far reports have moved each end, because there is a limit to it.
ALTER TABLE segments
    ADD COLUMN start_moved_ms integer NOT NULL DEFAULT 0,
    ADD COLUMN end_moved_ms   integer NOT NULL DEFAULT 0;

-- Set for a second look at one place where viewers missed a pause. What it finds is added to
-- the published analysis.
ALTER TABLE analyses ADD COLUMN look_ms integer CHECK (look_ms >= 0);
