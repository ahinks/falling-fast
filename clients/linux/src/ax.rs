//! The core's `Accessibility` over AT-SPI: read the bound target's tree, and
//! act on its elements without the pointer (Action, Component.GrabFocus,
//! EditableText). Generic over the D-Bus seam so it is tested on any OS.

use fallingfast_client_core::backend::{Accessibility, AxAction, NOT_OFFERED};
use fallingfast_client_core::privacy::{AxNode, ProcessProbe, TargetBinding};
use fallingfast_client_core::protocol::AxElement;

use crate::atspi::{self, Listed, PRESS_ACTIONS, Source};

pub struct AtspiAx<S: Source> {
    pub src: S,
    probe: Box<dyn ProcessProbe>,
    /// Objects behind the last tree read (the session re-reads right before acting).
    listed: Vec<Listed>,
    last_target: Option<TargetBinding>,
    /// There is a pointer to click what takes no press.
    pointer: bool,
}

impl<S: Source> AtspiAx<S> {
    pub fn new(src: S, probe: Box<dyn ProcessProbe>) -> Self {
        AtspiAx {
            src,
            probe,
            listed: Vec::new(),
            last_target: None,
            pointer: false,
        }
    }

    /// For a desktop with a pointer of its own.
    pub fn with_pointer(mut self) -> Self {
        self.pointer = true;
        self
    }
}

impl<S: Source> AtspiAx<S> {
    fn read(
        &mut self,
        target: TargetBinding,
        region: [f64; 4],
        frame: [u32; 2],
        whole: bool,
    ) -> Result<Vec<AxNode>, String> {
        let (mut roots, listed) = atspi::read_tree(&mut self.src, target, self.probe.as_ref(), region, frame, whole)?;
        // Qt says neither of a field. Taking a low one for a single line can cost
        // a draft: only on a desktop of its own, where nobody else writes one.
        if self.pointer && listed.first().is_some_and(|l| self.src.wants_keys(&l.obj)) {
            let low = ONE_LINE * f64::from(frame[1]) / region[3];
            roots.iter_mut().for_each(|n| low_fields(n, low));
        }
        self.listed = listed;
        self.last_target = Some(target);
        Ok(roots)
    }

    fn found(&self, element: &AxElement) -> Option<atspi::ObjRef> {
        let rect = [element.x, element.y, element.w, element.h];
        let (title, label) = (element.title.as_ref(), element.label.as_ref());
        atspi::find(&self.listed, &element.role, title, label, rect).map(|l| l.obj.clone())
    }
}

impl<S: Source> Accessibility for AtspiAx<S> {
    fn tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.read(target, region, frame, false)
    }

    fn whole_tree(&mut self, target: TargetBinding, region: [f64; 4], frame: [u32; 2]) -> Result<Vec<AxNode>, String> {
        self.read(target, region, frame, true)
    }

    fn act(&mut self, target: TargetBinding, element: &AxElement, action: &AxAction) -> Result<&'static str, String> {
        if self.last_target != Some(target) || self.probe.start_time(target.pid) != Some(target.start_time) {
            return Err("stale_target".into());
        }
        let found = self.found(element).ok_or("stale_target")?;
        match action {
            // "press #N" on a text field only focuses it (the planner prompt
            // says so). Its own "activate" action is Enter: it would submit.
            AxAction::Press if element.role == "field" => self.src.grab_focus(&found).map(|_| "ax-focus"),
            AxAction::Press
                if self.pointer
                    && matches!(element.role.as_str(), "button" | "menuitem" | "checkbox" | "radio")
                    && self.src.stalls(&found) =>
            {
                Err(format!("{NOT_OFFERED} press that leaves the app answering"))
            }
            AxAction::Press => {
                // "Toggle" on a row of Qt's selects it, or no longer: a click opens and chooses.
                let row = self.pointer && matches!(element.role.as_str(), "row" | "cell");
                let all = &PRESS_ACTIONS[..PRESS_ACTIONS.len() - usize::from(row)];
                self.src.do_action(&found, all).map(|_| "ax-press")
            }
            AxAction::Focus => self.src.grab_focus(&found).map(|_| "ax-focus"),
            AxAction::Insert(text) => {
                let over = element.single_line == Some(true);
                self.src.insert_text(&found, text, over).map(|_| "ax-insert")
            }
            AxAction::Show { focus } => self.src.show(&found, *focus).map(|_| "ax-show"),
        }
    }

    fn cut_name(&mut self, target: TargetBinding, path: &str) -> bool {
        // Where it is does not matter: any region will do.
        let read = self.read(target, [0.0, 0.0, 1.0, 1.0], [1, 1], false);
        self.last_target = None;
        let mut names = self.listed.iter().filter_map(|l| Some((&l.obj, l.name.as_ref()?)));
        match (read, names.next(), names.next()) {
            (Ok(_), Some((obj, name)), None) if name.len() > path.len() && name.starts_with(path) => {
                self.src.cut_text(obj, path.chars().count() as i32).is_ok()
            }
            _ => false,
        }
    }

    fn wants_keys(&mut self, _target: TargetBinding, field: &AxElement) -> bool {
        self.found(field).is_some_and(|obj| self.src.wants_keys(&obj))
    }
}

/// The most a field of one line is high, in points.
const ONE_LINE: f64 = 40.0;

fn low_fields(n: &mut AxNode, low: f64) {
    n.single_line |=
        n.role == "field" && n.rect[3] as f64 <= low && !n.value.as_ref().is_some_and(|v| v.contains('\n'));
    n.children.iter_mut().for_each(|c| low_fields(c, low));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atspi::tests::{Alive, FakeBus, obj};
    use fallingfast_client_core::privacy::element_table;
    use std::collections::HashMap;

    #[test]
    fn only_the_name_field_with_the_focus_in_a_dialog_is_cut() {
        use crate::atspi::{ROLE_DIALOG, has_state, state};
        let target = TargetBinding { pid: 10, start_time: 7 };
        let left = |role: u32, text: &str, bits: &[u32], path: &str| {
            let mut bus = FakeBus::default();
            bus.pids.insert(":1.5".into(), 10);
            let (window, name) = (obj(":1.5", "/w"), obj(":1.5", "/name"));
            let root = obj(":1.5", "/org/a11y/atspi/accessible/root");
            bus.add(root, "application", 75, "app", [0, 0, 0, 0], vec![window.clone()], None);
            bus.add(
                window,
                "window",
                role,
                "Save As",
                [0, 0, 400, 300],
                vec![name.clone()],
                None,
            );
            bus.add(name.clone(), "text", 61, "Name:", [9, 9, 90, 20], vec![], Some(text));
            let states = &mut bus.nodes.get_mut(&name).unwrap().0.states;
            for b in bits {
                states[(b / 32) as usize] |= 1 << (b % 32);
            }
            assert!(has_state(states, state::SHOWING));
            let mut ax = AtspiAx::new(bus, Box::new(Alive(HashMap::from([(10, 7)]))));
            let said = ax.cut_name(target, path);
            assert_eq!(said, !ax.src.acted.is_empty());
            ax.src.acted.pop().map(|(what, _)| what)
        };
        let cleared = |role, text, bits: &[u32]| left(role, text, bits, "") == Some("cut 0".into());
        assert!(cleared(ROLE_DIALOG, "list.txt", &[state::FOCUSED]));
        assert!(!cleared(ROLE_DIALOG, "list.txt", &[]), "the focus is elsewhere");
        assert!(!cleared(23, "my notes", &[state::FOCUSED]), "a document's own window");
        assert!(!cleared(ROLE_DIALOG, "", &[state::FOCUSED]), "nothing to empty");
        assert!(!cleared(ROLE_DIALOG, "a\nb", &[state::FOCUSED]));
        assert!(!cleared(ROLE_DIALOG, "a", &[state::FOCUSED, state::MULTI_LINE]));
        // What the dialog completed behind the end of what was typed goes.
        let after = |text| left(ROLE_DIALOG, text, &[state::FOCUSED], "/é/a.txt");
        assert_eq!(after("/é/a.txt1246"), Some("cut 8".into()));
        assert_eq!(after("/é/a.txt"), None);
        assert_eq!(after("something else"), None);
    }

    #[test]
    fn acts_on_the_listed_object_and_refuses_stale_ones() {
        let target = TargetBinding { pid: 10, start_time: 7 };
        let mut ax = AtspiAx::new(FakeBus::fixture(), Box::new(Alive(HashMap::from([(10, 7)]))));
        let region = [100.0, 100.0, 400.0, 300.0];
        let roots = ax.tree(target, region, [400, 300]).unwrap();
        let (table, _) = element_table(&roots, target, [400, 300]);
        let go = table.iter().find(|e| e.title.as_deref() == Some("Go")).unwrap().clone();
        let name = table
            .iter()
            .find(|e| e.title.as_deref() == Some("Name"))
            .unwrap()
            .clone();
        assert_eq!(ax.act(target, &go, &AxAction::Press), Ok("ax-press"));
        assert_eq!(ax.act(target, &name, &AxAction::Focus), Ok("ax-focus"));
        // Never the field's own "activate", which is Enter in GTK.
        assert_eq!(ax.act(target, &name, &AxAction::Press), Ok("ax-focus"));
        assert_eq!(ax.act(target, &name, &AxAction::Insert("hi".into())), Ok("ax-insert"));
        assert_eq!(
            ax.src.acted,
            vec![
                ("press".into(), obj(":1.5", "/go")),
                ("focus".into(), obj(":1.5", "/name")),
                ("focus".into(), obj(":1.5", "/name")),
                ("insert hi".into(), obj(":1.5", "/name"))
            ]
        );
        let mut moved = go.clone();
        moved.x += 5;
        assert_eq!(ax.act(target, &moved, &AxAction::Press), Err("stale_target".into()));
        let other = TargetBinding { pid: 20, start_time: 9 };
        assert_eq!(ax.act(other, &go, &AxAction::Press), Err("stale_target".into()));
        // A password field is never in the table, so it can not be typed into.
        let pw = AxElement {
            role: "field".into(),
            title: Some("Password".into()),
            x: 10,
            y: 40,
            w: 200,
            h: 24,
            ..Default::default()
        };
        assert_eq!(
            ax.act(target, &pw, &AxAction::Insert("x".into())),
            Err("stale_target".into())
        );
    }

    #[test]
    fn a_low_field_of_qt_is_one_line_on_a_desktop_of_its_own() {
        let target = TargetBinding { pid: 10, start_time: 7 };
        let one_line = |own: bool, qt: bool, zoom: u32| {
            let mut src = FakeBus::fixture();
            src.qt = qt;
            let mut ax = AtspiAx::new(src, Box::new(Alive(HashMap::from([(10, 7)]))));
            ax.pointer = own;
            // The field is 30 points high.
            let region = [100.0, 100.0, 400.0 / f64::from(zoom), 300.0 / f64::from(zoom)];
            let roots = ax.tree(target, region, [400, 300]).unwrap();
            let (table, _) = element_table(&roots, target, [400, 300]);
            let name = table.iter().find(|e| e.title.as_deref() == Some("Name")).unwrap();
            assert_eq!(ax.wants_keys(target, name), qt);
            name.single_line == Some(true)
        };
        assert!(one_line(true, true, 1) && one_line(true, true, 2));
        assert!(!one_line(false, true, 1), "it may be a message the user is writing");
        assert!(!one_line(true, false, 1), "others say it themselves");
    }

    #[test]
    fn a_gtk_3_button_is_left_to_the_pointer_where_there_is_one() {
        let target = TargetBinding { pid: 10, start_time: 7 };
        let press = |pointer: bool, stalls: bool| {
            let mut bus = FakeBus::fixture();
            bus.stalls = stalls;
            let mut ax = AtspiAx::new(bus, Box::new(Alive(HashMap::from([(10, 7)]))));
            ax.pointer = pointer;
            let roots = ax.tree(target, [100.0, 100.0, 400.0, 300.0], [400, 300]).unwrap();
            let (table, _) = element_table(&roots, target, [400, 300]);
            let go = table.iter().find(|e| e.title.as_deref() == Some("Go")).unwrap();
            let done = ax.act(target, go, &AxAction::Press);
            (done, ax.src.acted.len())
        };
        assert_eq!(
            press(false, true),
            (Ok("ax-press"), 1),
            "the person's pointer is not ours"
        );
        assert_eq!(press(true, false), (Ok("ax-press"), 1));
        let (done, acted) = press(true, true);
        assert!(done.unwrap_err().starts_with(NOT_OFFERED) && acted == 0);
    }
}
