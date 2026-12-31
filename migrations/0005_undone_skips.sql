-- Set once enough viewers undid an automatic skip. Their events are deleted after 90 days,
-- and the skip must not become automatic again because of that.
ALTER TABLE segments ADD COLUMN disliked boolean NOT NULL DEFAULT false;
CREATE INDEX viewer_events_by_segment ON viewer_events (segment_id, client_id)
    WHERE segment_id IS NOT NULL;
