//! Tux at his mouse, next to the name. He is calm as long as nothing runs. While the app clicks he is angry, and hammers on his mouse. Drawn for this app, in
//! his own colors: black, white and orange. Only the line around him follows the look, so that his black back shows on a dark window.

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg::{Options, Resolvers, Tree};

use super::canvas::Picture;
use super::theme::{Ink, Theme};

const FILE: &str = include_str!("../../assets/tux.svg");
const SHAPE: (i32, i32) = (340, 258);
const AROUND: &str = "#5a5a5a"; // the line around him, in the file
/// What each pose leaves out of the file: calm, and angry with his flipper up and down.
const WITHOUT: [&[&str]; 3] = [&["angry", "up", "down"], &["calm", "down"], &["calm", "up"]];

/// A drawing as large as this.
pub fn render(svg: &str, w: i32, h: i32) -> Option<Picture> {
    let tree = Tree::from_str(svg, &Options::default(), &Resolvers::default()).ok()?;
    let mut map = Pixmap::new(w as u32, h as u32)?;
    let size = tree.size();
    resvg::render(&tree, Transform::from_scale(w as f32 / size.width(), h as f32 / size.height()), &mut map.as_mut());
    let pixels = map.pixels().iter().map(|p| (p.alpha() as u32) << 24 | (p.red() as u32) << 16 | (p.green() as u32) << 8 | p.blue() as u32).collect();
    Some(Picture { w, h, pixels })
}

/// The file has the parts of all poses, each between two marks.
fn posed(pose: usize) -> String {
    WITHOUT[pose].iter().fold(FILE.to_string(), |mut text, name| {
        let (start, end) = (format!("<!--{name}-->"), format!("<!--/{name}-->"));
        if let (Some(from), Some(to)) = (text.find(&start), text.find(&end)) {
            text.replace_range(from..to + end.len(), "");
        }
        text
    })
}

#[derive(Default)]
pub struct Logo {
    drawn: Option<(u32, i32, i32)>,
    pictures: [Option<Picture>; WITHOUT.len()],
}

impl Logo {
    pub fn width(high: i32) -> i32 {
        high * SHAPE.0 / SHAPE.1
    }

    /// pose: 0 is calm, 1 and 2 are angry.
    pub fn picture(&mut self, theme: &Theme, w: i32, h: i32, pose: usize) -> &Picture {
        let around = theme.ink(Ink::Dim);
        if self.drawn != Some((around, w, h)) {
            *self = Logo { drawn: Some((around, w, h)), ..Logo::default() };
        }
        let pose = pose.min(WITHOUT.len() - 1);
        self.pictures[pose].get_or_insert_with(|| render(&posed(pose).replace(AROUND, &format!("#{around:06x}")), w, h).unwrap_or_else(|| Picture::new(w, h)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_drawings_are_whole_and_differ() {
        let [calm, up, down] = [0, 1, 2].map(|pose| render(&posed(pose), 170, 129).unwrap());
        for (one, other) in [(&calm, &up), (&calm, &down), (&up, &down)] {
            assert!(one.pixels != other.pixels && one.pixels.iter().filter(|p| **p >> 24 == 255).count() > 6000);
        }
        assert!(FILE.contains(AROUND) && WITHOUT.iter().flat_map(|names| names.iter()).all(|name| FILE.contains(&format!("<!--/{name}-->"))));
        assert!(render(std::str::from_utf8(crate::menu_entry::ICON).unwrap(), 64, 64).is_some());
    }
}
