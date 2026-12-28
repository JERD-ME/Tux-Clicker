//! What screen readers get to know: the same as the window shows, as words and as things to use.

use std::hash::{DefaultHasher, Hash, Hasher};

use accesskit::{Action, ActionData, ActionHandler, ActionRequest, ActivationHandler, DeactivationHandler, Node, NodeId, Rect as Area, Role as Part, Toggled, TreeId, TreeInfo, TreeUpdate};
use accesskit_unix::Adapter;

use super::Id;
use super::canvas::Rect;
use super::scene::{Role, Scene};
use crate::base::{Msg, Post};

/// What a screen reader wants. The number stands for a part of the window.
pub enum Wish {
    /// It has just come, and knows nothing yet.
    Look,
    Use(u64),
    Focus(u64),
    Set(u64, f64),
    Write(u64, String),
}

const ROOT: NodeId = NodeId(0);

fn number(of: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    of.hash(&mut hasher);
    hasher.finish() | 1
}

pub fn number_of(id: Id) -> u64 {
    number(id)
}

struct Ear(Post);

impl ActivationHandler for Ear {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.0.send(Msg::Reader(Wish::Look));
        None
    }
}

impl ActionHandler for Ear {
    fn do_action(&mut self, request: ActionRequest) {
        let n = request.target_node.0;
        let wish = match (request.action, request.data) {
            (Action::Click, _) => Wish::Use(n),
            (Action::Focus, _) => Wish::Focus(n),
            (Action::SetValue, Some(ActionData::NumericValue(value))) => Wish::Set(n, value),
            (Action::SetValue, Some(ActionData::Value(text))) => Wish::Write(n, text.into()),
            _ => return,
        };
        self.0.send(Msg::Reader(wish));
    }
}

impl DeactivationHandler for Ear {
    fn deactivate_accessibility(&mut self) {}
}

pub struct Reader {
    adapter: Adapter,
    active: bool,
}

impl Reader {
    pub fn new(post: Post) -> Reader {
        Reader { adapter: Adapter::new(Ear(post.clone()), Ear(post.clone()), Ear(post)), active: false }
    }

    /// Costs next to nothing while no screen reader is there.
    pub fn update(&mut self, scene: &Scene, focus: Option<Id>, active: bool, value: impl Fn(Id) -> Option<Value>) {
        self.adapter.update_if_active(|| tree(scene, focus, value));
        if active != self.active {
            self.active = active;
            self.adapter.update_window_focus_state(active);
        }
    }
}

fn area(at: Rect) -> Area {
    Area { x0: at.x as f64, y0: at.y as f64, x1: at.right() as f64, y1: at.bottom() as f64 }
}

/// What is typed in a field.
pub enum Value {
    /// The number, the least and the most.
    Number(u32, u32, u32),
    Name(String),
}

fn tree(scene: &Scene, focus: Option<Id>, value: impl Fn(Id) -> Option<Value>) -> TreeUpdate {
    let mut parts: Vec<(Rect, NodeId, Node)> = vec![];
    for (n, (at, words)) in scene.words.iter().enumerate() {
        if parts.iter().any(|p| p.2.label() == Some(words)) {
            continue;
        }
        let mut node = Node::new(Part::Label);
        node.set_label(words.as_str());
        node.set_value(words.as_str());
        node.set_bounds(area(*at));
        parts.push((*at, NodeId(number(("words", n))), node));
    }
    for spot in scene.spots.iter().filter(|s| s.role != Role::Mouse) {
        let typed = value(spot.id);
        let mut node = Node::new(match spot.role {
            Role::Check(_) => Part::CheckBox,
            Role::Radio(_) => Part::RadioButton,
            Role::Field if matches!(typed, Some(Value::Name(_))) => Part::TextInput,
            Role::Field => Part::SpinButton,
            Role::Tab(_) => Part::Tab,
            Role::Pad => Part::Pane,
            Role::Button | Role::Mouse => Part::Button,
        });
        node.set_label(spot.name.as_str());
        node.set_bounds(area(spot.at));
        match spot.role {
            Role::Check(on) | Role::Radio(on) => node.set_toggled(if on { Toggled::True } else { Toggled::False }),
            Role::Tab(on) => node.set_selected(on),
            _ => {}
        }
        match typed {
            Some(Value::Number(now, least, most)) => {
                node.set_numeric_value(now as f64);
                node.set_min_numeric_value(least as f64);
                node.set_max_numeric_value(most as f64);
                node.add_action(Action::SetValue);
            }
            Some(Value::Name(text)) => {
                node.set_value(text);
                node.add_action(Action::SetValue);
            }
            None if spot.enabled => node.add_action(Action::Click),
            None => {}
        }
        if spot.enabled {
            node.add_action(Action::Focus);
        } else {
            node.set_disabled();
        }
        parts.push((spot.at, NodeId(number_of(spot.id)), node));
    }
    parts.sort_by_key(|(at, ..)| (at.y, at.x));
    let mut root = Node::new(Part::Window);
    root.set_label("Tux Clicker");
    root.set_children(parts.iter().map(|p| p.1).collect::<Vec<_>>());
    let focus = focus.map(|id| NodeId(number_of(id))).filter(|id| parts.iter().any(|p| p.1 == *id)).unwrap_or(ROOT);
    let nodes = std::iter::once((ROOT, root)).chain(parts.into_iter().map(|(_, id, node)| (id, node))).collect();
    TreeUpdate { nodes, tree: Some(TreeInfo::new(ROOT)), tree_id: TreeId::ROOT, focus }
}
