-- Problems viewers point out with the button under the video. Nothing in them says who sent them.
CREATE TABLE reports (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    video_id    text NOT NULL REFERENCES videos ON DELETE CASCADE,
    problem     text NOT NULL CHECK (problem IN ('wrong_skip', 'missed_pause', 'bad_timing')),
    at_ms       integer NOT NULL CHECK (at_ms >= 0),
    duration_ms integer NOT NULL,
    segment_id  bigint REFERENCES segments ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK (at_ms <= duration_ms)
);
CREATE INDEX reports_by_video ON reports (video_id);
CREATE INDEX reports_by_age ON reports (created_at);
