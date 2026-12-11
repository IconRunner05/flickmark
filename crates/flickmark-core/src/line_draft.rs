use crate::document::{PointF, Shape};
use crate::drawing::snapped_to_45_degrees;
use crate::history::Command;
use crate::look::Look;

/// A line or arrow drawn a click at a time: each click adds a point, and it ends on Enter,
/// Esc or a double-click. It starts from a click, not a drag, with the line or arrow tool.
#[derive(Clone, Debug, PartialEq)]
pub struct LineDraft {
    kind: LineKind,
    look: Look,
    start: PointF,
    /// The points clicked after `start`, in order.
    rest: Vec<PointF>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LineKind {
    Arrow,
    Line,
}

impl LineDraft {
    pub(crate) fn new(kind: LineKind, look: Look, start: PointF) -> Self {
        Self {
            kind,
            look,
            start,
            rest: Vec::new(),
        }
    }

    /// Where the line starts: the first click.
    #[must_use]
    pub fn start(&self) -> PointF {
        self.start
    }

    /// A click at `at`: a new point there, `constrained` while Shift is held to 45 degrees from
    /// the last one. A click on the last point adds nothing.
    pub fn add_point(&mut self, at: PointF, constrained: bool) {
        let at = self.placed(at, constrained);
        if at != self.last() {
            self.rest.push(at);
        }
    }

    /// Backspace: the last point clicked goes. `false` when only the start was left, so the
    /// draft is dropped.
    pub fn remove_point(&mut self) -> bool {
        self.rest.pop().is_some()
    }

    /// The line as it would be with one more point at `pointer`, for the canvas to show.
    #[must_use]
    pub fn preview(&self, pointer: PointF, constrained: bool) -> Option<Command> {
        let mut points = self.rest.clone();
        let at = self.placed(pointer, constrained);
        if at != self.last() {
            points.push(at);
        }
        self.command(points)
    }

    /// The edit the finished line makes: `None` while only its start is placed.
    #[must_use]
    pub fn finished(&self) -> Option<Command> {
        self.command(self.rest.clone())
    }

    fn command(&self, mut rest: Vec<PointF>) -> Option<Command> {
        let to = rest.pop()?;
        let (from, bends) = (self.start, rest);
        let shape = match self.kind {
            LineKind::Arrow => Shape::Arrow { from, bends, to },
            LineKind::Line => Shape::Line { from, bends, to },
        };
        let (shape, style) = self.look.dress(shape);
        Some(Command::Add { shape, style })
    }

    fn last(&self) -> PointF {
        self.rest.last().copied().unwrap_or(self.start)
    }

    fn placed(&self, at: PointF, constrained: bool) -> PointF {
        if constrained {
            snapped_to_45_degrees(self.last(), at)
        } else {
            at
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::point;
    use crate::tool::Tool;

    fn draft() -> LineDraft {
        LineDraft::new(
            LineKind::Arrow,
            Look::default_for(Tool::Arrow),
            point(0.0, 0.0),
        )
    }

    fn arrow(command: Option<Command>) -> Option<(PointF, Vec<PointF>, PointF)> {
        match command? {
            Command::Add {
                shape: Shape::Arrow { from, bends, to },
                ..
            } => Some((from, bends, to)),
            other => panic!("an arrow, not {other:?}"),
        }
    }

    #[test]
    fn each_click_adds_a_bend_and_the_last_point_is_the_tip() {
        let mut draft = draft();
        assert_eq!(arrow(draft.finished()), None, "a start alone draws nothing");
        draft.add_point(point(50.0, 0.0), false);
        draft.add_point(point(50.0, 50.0), false);
        draft.add_point(point(50.0, 50.0), false);
        assert_eq!(
            arrow(draft.finished()),
            Some((point(0.0, 0.0), vec![point(50.0, 0.0)], point(50.0, 50.0)))
        );
        assert_eq!(
            arrow(draft.preview(point(90.0, 50.0), false)),
            Some((
                point(0.0, 0.0),
                vec![point(50.0, 0.0), point(50.0, 50.0)],
                point(90.0, 50.0)
            ))
        );
    }

    #[test]
    fn backspace_takes_off_the_last_point_and_past_the_start_drops_the_draft() {
        let mut draft = draft();
        draft.add_point(point(50.0, 0.0), false);
        draft.add_point(point(50.0, 50.0), false);
        assert!(draft.remove_point());
        assert_eq!(
            arrow(draft.finished()),
            Some((point(0.0, 0.0), Vec::new(), point(50.0, 0.0)))
        );
        assert!(draft.remove_point());
        assert!(!draft.remove_point());
    }

    #[test]
    fn shift_puts_each_new_segment_on_45_degrees_from_the_last_point() {
        let mut draft = draft();
        draft.add_point(point(50.0, 3.0), true);
        assert_eq!(
            arrow(draft.preview(point(53.0, 40.0), true)),
            Some((point(0.0, 0.0), vec![point(50.0, 0.0)], point(50.0, 40.0)))
        );
    }
}
