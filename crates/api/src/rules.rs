//! What to do with a segment, where viewers' skips point, and what their reports change. No I/O.

use std::collections::HashSet;

use uuid::Uuid;

/// Confidence from which a segment is skipped automatically.
const AUTO: f64 = 0.85;
/// Confidence from which a skip button is offered.
pub const OFFER: f64 = 0.5;
/// Different people needed before viewers' behaviour counts at all.
pub const MIN_PEOPLE: i64 = 3;
/// People press skip a while after they lose interest.
const REACTION_MS: i32 = 10_000;
/// Skips starting within this distance belong to the same spot.
const CLUSTER_MS: i32 = 10_000;
/// Two browsers mean the same pause, or the same edit of a video, within this distance.
pub const SAME_MS: i32 = 1_500;
/// Players round lengths differently; anything beyond this is another edit. The extension's rule.
pub const SAME_LENGTH_MS: i32 = 2_500;
/// How long after a missed pause people still report it.
pub const REPORT_LATE_MS: i32 = 60_000;
/// Reports of a missed pause this close to each other are about the same one.
pub const SAME_REPORT_MS: i32 = 30_000;
/// How far reports move the start or end of a skip each time, and at most in total.
const MOVE_MS: i32 = 1_000;
const MAX_MOVE_MS: i32 = 5_000;
/// A skip is never made shorter than this.
const MIN_SKIP_MS: i32 = 1_000;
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
    /// Enough people went back at some time, even if their events are deleted by now.
    pub disliked: bool,
}

/// Whether enough of the people a segment was skipped for went back.
pub fn disliked(skipped: i64, undone: i64) -> bool {
    undone >= MIN_PEOPLE && undone as f64 >= UNDO_SHARE * skipped.max(undone) as f64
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
    let disliked = votes.disliked || disliked(votes.skipped, votes.undone);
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
    /// The random ID of the browser. Anyone can make one up.
    pub client: Uuid,
    /// The connection it came from. This is what counts as a person.
    pub sender: Uuid,
    pub from_ms: i32,
    pub to_ms: i32,
}

/// Pauses that two different browsers on different connections found, as the part both agree on.
/// None overlap each other or `taken`.
pub fn agreed(found: &[Span], taken: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut taken = taken.to_vec();
    let mut out = Vec::new();
    for (i, a) in found.iter().enumerate() {
        for b in &found[i + 1..] {
            let same = a.client != b.client
                && a.sender != b.sender
                && (a.from_ms - b.from_ms).abs() <= SAME_MS
                && (a.to_ms - b.to_ms).abs() <= SAME_MS;
            let (from, to) = (a.from_ms.max(b.from_ms), a.to_ms.min(b.to_ms));
            if same && from < to && taken.iter().all(|t| to <= t.0 || from >= t.1) {
                taken.push((from, to));
                out.push((from, to));
            }
        }
    }
    out
}

/// Where enough people missed a pause that nothing explains, with the reports about it:
/// (report, time, sender), sorted by time.
pub fn place(reports: &[(i64, i32, Uuid)]) -> Option<(i32, Vec<i64>)> {
    reports.iter().enumerate().find_map(|(i, (_, first, _))| {
        let same: Vec<_> = reports[i..]
            .iter()
            .take_while(|(_, at, _)| at - first <= SAME_REPORT_MS)
            .collect();
        let people: HashSet<_> = same.iter().map(|(.., sender)| sender).collect();
        let last = same.last()?.1;
        (people.len() as i64 >= MIN_PEOPLE).then(|| (last, same.iter().map(|r| r.0).collect()))
    })
}

/// A place where viewers say they missed a pause, compared with the segments of the video.
/// Returns the one they mean: the one they are in, or else the last one that ended.
pub fn meant(at_ms: i32, segments: &[(i64, i32, i32)]) -> Option<i64> {
    segments
        .iter()
        .filter(|(_, start, end)| *start <= at_ms && *end >= at_ms - REPORT_LATE_MS)
        .max_by_key(|(_, start, end)| (*end.min(&at_ms), *start))
        .map(|(id, ..)| *id)
}

/// The start and end of a skip, and how far reports have moved them already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Times {
    pub start_ms: i32,
    pub end_ms: i32,
    pub start_moved_ms: i32,
    pub end_moved_ms: i32,
}

/// What viewers say is wrong with the times of a skip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timing {
    StartsEarly,
    StartsLate,
    EndsEarly,
    EndsLate,
}

impl Timing {
    pub fn as_str(self) -> &'static str {
        match self {
            Timing::StartsEarly => "starts_early",
            Timing::StartsLate => "starts_late",
            Timing::EndsEarly => "ends_early",
            Timing::EndsLate => "ends_late",
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Timing::StartsEarly => Timing::StartsLate,
            Timing::StartsLate => Timing::StartsEarly,
            Timing::EndsEarly => Timing::EndsLate,
            Timing::EndsLate => Timing::EndsEarly,
        }
    }

    /// The times one step better, or `None` at the limit.
    pub fn fix(self, mut t: Times, duration_ms: i32) -> Option<Times> {
        let (end, moved, by) = match self {
            Timing::StartsEarly => (&mut t.start_ms, &mut t.start_moved_ms, MOVE_MS),
            Timing::StartsLate => (&mut t.start_ms, &mut t.start_moved_ms, -MOVE_MS),
            Timing::EndsEarly => (&mut t.end_ms, &mut t.end_moved_ms, MOVE_MS),
            Timing::EndsLate => (&mut t.end_ms, &mut t.end_moved_ms, -MOVE_MS),
        };
        *end += by;
        *moved += by;
        let allowed = moved.abs() <= MAX_MOVE_MS
            && t.start_ms >= 0
            && t.end_ms <= duration_ms
            && t.end_ms - t.start_ms >= MIN_SKIP_MS;
        allowed.then_some(t)
    }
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
        let skippers: HashSet<_> = cluster.iter().map(|s| s.sender).collect();
        let mut viewers = skippers.clone();
        viewers.extend(
            watched
                .iter()
                .filter(|w| w.from_ms <= last && w.to_ms >= first.from_ms)
                .map(|w| w.sender),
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
        disliked: false,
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
            disliked: false,
        };
        assert_eq!(action(true, 0.95, "none", undone), Some(Action::Button));
        assert_eq!(action(true, 0.95, "approved", undone), Some(Action::Skip));
        assert_eq!(action(true, 0.95, "rejected", NONE), None);
        // It stays a button after the events are deleted, whatever viewers' own skips say.
        let remembered = Votes {
            lead: true,
            disliked: true,
            ..NONE
        };
        assert_eq!(action(true, 0.95, "none", remembered), Some(Action::Button));
        assert_eq!(
            action(true, 0.95, "approved", remembered),
            Some(Action::Skip)
        );
        // Two people are not enough, nor are a few among many.
        assert_eq!(
            action(
                true,
                0.95,
                "none",
                Votes {
                    skipped: 2,
                    undone: 2,
                    ..NONE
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
                    ..NONE
                }
            ),
            Some(Action::Skip)
        );
    }

    fn span(client: u128, from: i32, to: i32) -> Span {
        Span {
            client: Uuid::from_u128(client),
            sender: Uuid::from_u128(client),
            from_ms: from,
            to_ms: to,
        }
    }

    #[test]
    fn a_pause_needs_two_browsers() {
        let one = [span(1, 60_000, 90_000), span(1, 60_250, 90_000)];
        assert!(agreed(&one, &[]).is_empty());
        let apart = [span(1, 60_000, 90_000), span(2, 60_000, 95_000)];
        assert!(agreed(&apart, &[]).is_empty());

        let three = [
            span(1, 60_000, 90_000),
            span(2, 60_500, 89_750),
            span(3, 60_250, 90_000),
        ];
        assert_eq!(agreed(&three, &[]), [(60_500, 89_750)]);
        assert!(agreed(&three, &[(80_000, 100_000)]).is_empty());
    }

    /// Anyone can make up browsers, so those behind one connection are one person.
    #[test]
    fn made_up_browsers_count_once() {
        let mut fakes = [
            span(1, 60_000, 90_000),
            span(2, 60_000, 90_000),
            span(3, 60_000, 90_000),
        ];
        assert_eq!(agreed(&fakes, &[]).len(), 1);
        assert_eq!(leads(&fakes, &[]).len(), 1);
        for fake in &mut fakes {
            fake.sender = Uuid::from_u128(1);
        }
        assert!(agreed(&fakes, &[]).is_empty());
        assert!(leads(&fakes, &[]).is_empty());
    }

    #[test]
    fn a_missed_pause_is_the_one_just_before() {
        let segments = [
            (1, 10_000, 20_000),
            (2, 30_000, 50_000),
            (3, 90_000, 95_000),
        ];
        assert_eq!(meant(40_000, &segments), Some(2));
        assert_eq!(meant(25_000, &segments), Some(1));
        assert_eq!(meant(60_000, &segments), Some(2));
        assert_eq!(meant(5_000, &segments), None);
        assert_eq!(meant(160_000, &segments), None);
    }

    #[test]
    fn a_second_look_needs_different_people_at_one_place() {
        let at = |id: i64, at_ms: i32, who: u128| (id, at_ms, Uuid::from_u128(who));
        assert_eq!(
            place(&[at(1, 100_000, 1), at(2, 101_000, 1), at(3, 102_000, 1)]),
            None
        );
        assert_eq!(
            place(&[at(1, 10_000, 1), at(2, 100_000, 2), at(3, 200_000, 3)]),
            None
        );
        let reports = [
            at(1, 10_000, 9),
            at(2, 100_000, 1),
            at(3, 110_000, 2),
            at(4, 129_000, 3),
        ];
        assert_eq!(place(&reports), Some((129_000, vec![2, 3, 4])));
    }

    #[test]
    fn reports_move_an_end_only_so_far() {
        let times = Times {
            start_ms: 60_000,
            end_ms: 90_000,
            start_moved_ms: 0,
            end_moved_ms: 0,
        };
        let fix = |timing: Timing| timing.fix(times, 600_000).unwrap();
        assert_eq!(fix(Timing::StartsEarly).start_ms, 61_000);
        assert_eq!(fix(Timing::StartsLate).start_ms, 59_000);
        assert_eq!(fix(Timing::EndsEarly).end_ms, 91_000);
        assert_eq!(fix(Timing::EndsLate).end_ms, 89_000);

        let mut moved = times;
        for _ in 0..5 {
            moved = Timing::EndsLate.fix(moved, 600_000).unwrap();
        }
        assert_eq!((moved.end_ms, moved.end_moved_ms), (85_000, -5_000));
        assert_eq!(Timing::EndsLate.fix(moved, 600_000), None);
        // The way back is still open.
        assert!(Timing::EndsEarly.fix(moved, 600_000).is_some());

        assert_eq!(Timing::EndsEarly.fix(times, 90_500), None);
        let first = Times {
            start_ms: 500,
            ..times
        };
        assert_eq!(Timing::StartsLate.fix(first, 600_000), None);
        let short = Times {
            end_ms: 61_500,
            ..times
        };
        assert_eq!(Timing::EndsLate.fix(short, 600_000), None);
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
