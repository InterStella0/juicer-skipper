//! What to do with a segment, and where viewers' skips point. No I/O.

use std::collections::HashSet;

use uuid::Uuid;

/// Confidence from which a segment is skipped automatically.
const AUTO: f64 = 0.85;
/// Confidence from which a skip button is offered.
const OFFER: f64 = 0.5;
/// Different people needed before viewers' behaviour counts at all.
const MIN_PEOPLE: i64 = 3;
/// People press skip a while after they lose interest.
const REACTION_MS: i32 = 10_000;
/// Skips starting within this distance belong to the same spot.
const CLUSTER_MS: i32 = 10_000;
const LEAD_SHARE: f64 = 0.3;
const UNDO_SHARE: f64 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Skip,
    Button,
    Marker,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Votes {
    /// People for whom this segment was skipped automatically.
    pub skipped: i64,
    /// Of those, people who went back.
    pub undone: i64,
    /// Viewers' own skips point here.
    pub lead: bool,
}

/// `None` hides the segment. Viewers can move a segment between skip and button,
/// but a segment never exists only because people skipped there.
pub fn action(paused: bool, confidence: f64, review: &str, votes: Votes) -> Option<Action> {
    if review == "rejected" {
        return None;
    }
    if !paused {
        return (confidence >= OFFER).then_some(Action::Marker);
    }
    if review == "approved" {
        return Some(Action::Skip);
    }
    let disliked = votes.undone >= MIN_PEOPLE
        && votes.undone as f64 >= UNDO_SHARE * votes.skipped.max(votes.undone) as f64;
    if confidence < OFFER {
        None
    } else if disliked {
        Some(Action::Button)
    } else if confidence >= AUTO || votes.lead {
        Some(Action::Skip)
    } else {
        Some(Action::Button)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Span {
    pub client: Uuid,
    pub from_ms: i32,
    pub to_ms: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lead {
    pub start_ms: i32,
    pub end_ms: i32,
    pub skippers: i32,
    pub viewers: i32,
}

/// Groups manual skips by where they start, counting each person once.
pub fn leads(skips: &[Span], watched: &[Span]) -> Vec<Lead> {
    let mut skips = skips.to_vec();
    skips.sort_by_key(|s| s.from_ms);
    let mut out = Vec::new();
    let mut rest = skips.as_slice();
    while let Some(first) = rest.first() {
        let len = rest.partition_point(|s| s.from_ms - first.from_ms <= CLUSTER_MS);
        let (cluster, tail) = rest.split_at(len);
        rest = tail;

        let last = cluster[len - 1].from_ms;
        let skippers: HashSet<_> = cluster.iter().map(|s| s.client).collect();
        let mut viewers = skippers.clone();
        viewers.extend(
            watched
                .iter()
                .filter(|w| w.from_ms <= last && w.to_ms >= first.from_ms)
                .map(|w| w.client),
        );
        let share = skippers.len() as f64 / viewers.len() as f64;
        if skippers.len() as i64 >= MIN_PEOPLE && share >= LEAD_SHARE {
            let mut ends: Vec<_> = cluster.iter().map(|s| s.to_ms).collect();
            ends.sort_unstable();
            out.push(Lead {
                start_ms: (first.from_ms - REACTION_MS).max(0),
                end_ms: ends[ends.len() / 2].max(last),
                skippers: skippers.len() as i32,
                viewers: viewers.len() as i32,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Votes = Votes {
        skipped: 0,
        undone: 0,
        lead: false,
    };

    #[test]
    fn confidence_picks_the_action() {
        assert_eq!(action(true, 0.95, "none", NONE), Some(Action::Skip));
        assert_eq!(action(true, 0.6, "none", NONE), Some(Action::Button));
        assert_eq!(action(true, 0.3, "none", NONE), None);
        assert_eq!(action(false, 0.95, "none", NONE), Some(Action::Marker));
    }

    #[test]
    fn viewers_move_a_segment_but_reviews_win() {
        let lead = Votes { lead: true, ..NONE };
        assert_eq!(action(true, 0.6, "none", lead), Some(Action::Skip));
        assert_eq!(action(true, 0.3, "none", lead), None);
        let undone = Votes {
            skipped: 6,
            undone: 3,
            lead: true,
        };
        assert_eq!(action(true, 0.95, "none", undone), Some(Action::Button));
        assert_eq!(action(true, 0.95, "approved", undone), Some(Action::Skip));
        assert_eq!(action(true, 0.95, "rejected", NONE), None);
        // Two people are not enough, nor are a few among many.
        assert_eq!(
            action(
                true,
                0.95,
                "none",
                Votes {
                    skipped: 2,
                    undone: 2,
                    lead: false
                }
            ),
            Some(Action::Skip)
        );
        assert_eq!(
            action(
                true,
                0.95,
                "none",
                Votes {
                    skipped: 100,
                    undone: 3,
                    lead: false
                }
            ),
            Some(Action::Skip)
        );
    }

    fn span(client: u128, from: i32, to: i32) -> Span {
        Span {
            client: Uuid::from_u128(client),
            from_ms: from,
            to_ms: to,
        }
    }

    #[test]
    fn leads_need_different_people() {
        let one_person: Vec<_> = (0..9).map(|i| span(1, 60_000 + i, 90_000)).collect();
        assert!(leads(&one_person, &[]).is_empty());

        let three = [
            span(1, 60_000, 90_000),
            span(2, 63_000, 91_000),
            span(3, 65_000, 95_000),
        ];
        let got = leads(&three, &[]);
        assert_eq!(
            got,
            [Lead {
                start_ms: 50_000,
                end_ms: 91_000,
                skippers: 3,
                viewers: 3
            }]
        );
    }

    #[test]
    fn leads_need_a_share_of_viewers() {
        let skips = [
            span(1, 60_000, 90_000),
            span(2, 60_000, 90_000),
            span(3, 60_000, 90_000),
        ];
        let watched: Vec<_> = (10..30).map(|c| span(c, 0, 600_000)).collect();
        assert!(leads(&skips, &watched).is_empty());
    }
}
