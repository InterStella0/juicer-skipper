-- Pauses found by viewers' browsers fill in until the worker has analysed a video.
ALTER TABLE analyses ADD COLUMN source text NOT NULL DEFAULT 'worker'
    CHECK (source IN ('worker', 'viewers'));

-- Only from viewers who agreed to help. client_id is random and changes weekly.
CREATE TABLE found_pauses (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    video_id    text NOT NULL REFERENCES videos ON DELETE CASCADE,
    client_id   uuid NOT NULL,
    duration_ms integer NOT NULL,
    start_ms    integer NOT NULL CHECK (start_ms >= 0),
    end_ms      integer NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK (end_ms > start_ms AND end_ms <= duration_ms)
);
CREATE INDEX found_pauses_by_video ON found_pauses (video_id, client_id);
CREATE INDEX found_pauses_by_age ON found_pauses (created_at);
