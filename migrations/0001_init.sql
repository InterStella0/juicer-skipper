CREATE TABLE channels (
    id      text PRIMARY KEY,
    handle  text NOT NULL UNIQUE,
    name    text NOT NULL,
    enabled boolean NOT NULL DEFAULT true
);

CREATE TABLE videos (
    id                 text PRIMARY KEY CHECK (id ~ '^[A-Za-z0-9_-]{11}$'),
    channel_id         text,
    title              text,
    duration_ms        integer,
    active_analysis_id bigint,
    created_at         timestamptz NOT NULL DEFAULT now()
);

-- One row per run of the detector. Unfinished rows are also the job queue.
CREATE TABLE analyses (
    id               bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    video_id         text NOT NULL REFERENCES videos ON DELETE CASCADE,
    detector_version integer,
    status           text NOT NULL DEFAULT 'queued'
        CHECK (status IN ('queued', 'running', 'done', 'failed', 'not_reaction', 'not_eligible')),
    priority         integer NOT NULL DEFAULT 0,
    attempts         integer NOT NULL DEFAULT 0,
    available_at     timestamptz NOT NULL DEFAULT now(),
    lease_token      text,
    lease_until      timestamptz,
    error            text,
    created_at       timestamptz NOT NULL DEFAULT now(),
    finished_at      timestamptz
);
CREATE UNIQUE INDEX one_open_analysis_per_video ON analyses (video_id)
    WHERE status IN ('queued', 'running');
CREATE INDEX analyses_by_video ON analyses (video_id, id DESC);
CREATE INDEX analysis_queue ON analyses (priority DESC, id) WHERE status IN ('queued', 'running');

ALTER TABLE videos ADD FOREIGN KEY (active_analysis_id) REFERENCES analyses ON DELETE SET NULL;

CREATE TABLE segments (
    id          bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    analysis_id bigint NOT NULL REFERENCES analyses ON DELETE CASCADE,
    start_ms    integer NOT NULL CHECK (start_ms >= 0),
    end_ms      integer NOT NULL,
    kind        text NOT NULL CHECK (kind IN ('paused_talk', 'talk_over')),
    confidence  double precision NOT NULL CHECK (confidence BETWEEN 0 AND 1),
    signals     jsonb NOT NULL,
    review      text NOT NULL DEFAULT 'none' CHECK (review IN ('none', 'approved', 'rejected')),
    CHECK (end_ms > start_ms)
);
CREATE INDEX segments_by_analysis ON segments (analysis_id, start_ms);

-- Only from viewers who agreed to share. client_id is random and changes weekly.
CREATE TABLE viewer_events (
    id         bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    video_id   text NOT NULL REFERENCES videos ON DELETE CASCADE,
    client_id  uuid NOT NULL,
    kind       text NOT NULL CHECK (kind IN ('manual_skip', 'auto_skip', 'undo', 'watched')),
    method     text CHECK (method IN ('keyboard', 'scrub', 'button')),
    from_ms    integer NOT NULL CHECK (from_ms >= 0),
    to_ms      integer NOT NULL,
    segment_id bigint REFERENCES segments ON DELETE SET NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK (to_ms > from_ms)
);
CREATE INDEX viewer_events_by_video ON viewer_events (video_id, client_id);
CREATE INDEX viewer_events_by_age ON viewer_events (created_at);

-- Places where viewers tend to skip, recalculated from viewer_events.
CREATE TABLE leads (
    id       bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    video_id text NOT NULL REFERENCES videos ON DELETE CASCADE,
    start_ms integer NOT NULL,
    end_ms   integer NOT NULL,
    skippers integer NOT NULL,
    viewers  integer NOT NULL
);
CREATE INDEX leads_by_video ON leads (video_id);

INSERT INTO channels (id, handle, name) VALUES
    ('UCmDTrq0LNgPodDOFZiSbsww', '@xqcow', 'xQc'),
    ('UC5WEyghnbnTTnMtNU4fqYvQ', '@xqc_reacts', 'xQc Reacts');
