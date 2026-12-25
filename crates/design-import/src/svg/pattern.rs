//! Patterns that tile drawings of their own over a shape. A pattern that only
//! places one picture is handled where the shape is.

use roxmltree::Node;

use super::style::{PaintRef, Style, props};
use super::units::{Axis, Viewport, length};
use super::{Ctx, Importer, href, parse_transform, view_box, viewbox_transform};
use crate::error::Result;
use crate::types::{Paint, Rect, Transform};

impl<'a> Importer<'a> {
    /// The fill of `style` as a repeated tile, when it is such a pattern.
    pub(super) fn tiled(
        &mut self,
        style: &Style,
        bbox: Option<Rect>,
        ctx: &Ctx,
    ) -> Result<Option<Paint>> {
        let PaintRef::Url(id, _) = &style.fill else {
            return Ok(None);
        };
        let Some(&pattern) = self
            .ids
            .get(id.as_str())
            .filter(|n| n.tag_name().name() == "pattern")
        else {
            return Ok(None);
        };
        // Attributes and content may be inherited from another pattern.
        let mut chain = vec![pattern];
        while chain.len() < 8
            && let Some(next) = href(chain[chain.len() - 1])
                .and_then(|h| h.strip_prefix('#'))
                .and_then(|id| self.ids.get(id))
                .filter(|n| n.tag_name().name() == "pattern")
            && !chain.contains(next)
        {
            chain.push(*next);
        }
        let attr = |name: &str| chain.iter().find_map(|n| n.attribute(name));
        let Some(&content) = chain.iter().find(|n| n.children().any(|c| c.is_element())) else {
            return Ok(None);
        };
        if self.use_stack.contains(&content.id()) || self.use_stack.len() >= 4 {
            return Ok(None);
        }

        let boxed = attr("patternUnits") != Some("userSpaceOnUse");
        let content_boxed = attr("patternContentUnits") == Some("objectBoundingBox");
        let view = chain.iter().find_map(|n| view_box(*n));
        let Some(bbox) = bbox.filter(|b| b.width > 0.0 && b.height > 0.0) else {
            return Ok(None);
        };
        let unit = Viewport {
            width: 1.0,
            height: 1.0,
        };
        let side = |name: &str, axis| {
            let viewport = if boxed { unit } else { ctx.viewport };
            attr(name)
                .and_then(|v| length(v, axis, viewport, style.font_size))
                .unwrap_or(0.0)
        };
        let (mut x, mut y) = (side("x", Axis::X), side("y", Axis::Y));
        let (mut width, mut height) = (side("width", Axis::X), side("height", Axis::Y));
        if boxed {
            (x, y) = (bbox.x + x * bbox.width, bbox.y + y * bbox.height);
            (width, height) = (width * bbox.width, height * bbox.height);
        }
        if !(width > 0.0 && height > 0.0) {
            return Ok(None);
        }
        let transform = attr("patternTransform")
            .and_then(parse_transform)
            .unwrap_or_default()
            .then_inner(&Transform::translate(x, y));
        let inside = match view {
            Some(v) => viewbox_transform(
                v,
                attr("preserveAspectRatio"),
                Rect::new(0.0, 0.0, width, height),
            ),
            None if content_boxed => Transform::scale(bbox.width, bbox.height),
            None => Transform::IDENTITY,
        };

        // The content takes its style from where it is defined.
        let mut inherited = Style::default();
        let mut ancestors: Vec<_> = content.ancestors().filter(Node::is_element).collect();
        ancestors.reverse();
        for node in ancestors {
            inherited = inherited.inherit(&props(node, &self.sheet), ctx.viewport);
        }
        let inner = Ctx {
            style: inherited,
            transform: inside,
            viewport: Viewport { width, height },
            depth: ctx.depth + 1,
        };
        self.use_stack.push(content.id());
        let found = self.children(content, &inner);
        self.use_stack.pop();
        let mut layers = found?;
        if layers.is_empty() {
            return Ok(None);
        }
        for layer in &mut layers {
            layer.opacity *= style.fill_opacity;
        }
        Ok(Some(Paint::Pattern {
            layers,
            width,
            height,
            transform,
        }))
    }
}
