//! Prints what an import produces: `cargo run --example inspect -- file.psd`

use design_import::*;

fn main() {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: inspect <file>");
        std::process::exit(2);
    };
    let doc = match import_path(&path, &ImportOptions::default()) {
        Ok(doc) => doc,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    };
    println!(
        "{:?} {} × {} px, dpi {:?}",
        doc.format, doc.width, doc.height, doc.dpi
    );
    // Top layer first, like a layers panel.
    fn print(layers: &[Layer], depth: usize) {
        for layer in layers.iter().rev() {
            let what = match &layer.kind {
                LayerKind::Group(g) => match &g.artboard {
                    Some(a) => format!(
                        "artboard {}×{} at {},{}",
                        a.rect.width, a.rect.height, a.rect.x, a.rect.y
                    ),
                    None => "group".into(),
                },
                LayerKind::Adjustment(_) => "adjustment".into(),
                LayerKind::Image(r) => format!("image {}×{}", r.width, r.height),
                LayerKind::Text(t) => format!(
                    "text {:?} {} {}px w{}",
                    t.content,
                    t.runs.first().map_or("", |r| r.style.font_family.as_str()),
                    t.runs
                        .first()
                        .map_or(0.0, |r| (r.style.size * 100.0).round() / 100.0),
                    t.runs.first().map_or(0, |r| r.style.weight),
                ),
                LayerKind::Shape(s) => match &s.geometry {
                    Geometry::Rect { .. } => "rect".into(),
                    Geometry::Ellipse { .. } => "ellipse".into(),
                    Geometry::Path(p) => format!("path ({} segments)", p.len()),
                },
            };
            let mut flags = String::new();
            if !layer.visible {
                flags.push_str(" hidden");
            }
            if layer.opacity < 1.0 {
                flags.push_str(&format!(" {:.0}%", layer.opacity * 100.0));
            }
            if layer.blend_mode != BlendMode::Normal {
                flags.push_str(&format!(" {:?}", layer.blend_mode));
            }
            if layer.clipped {
                flags.push_str(" clipped");
            }
            if layer.mask.is_some() {
                flags.push_str(" mask");
            }
            if layer.clip.is_some() {
                flags.push_str(" clip-path");
            }
            let bounds = layer.bounds.map_or(String::new(), |b| {
                format!(" [{:.0},{:.0} {:.0}×{:.0}]", b.x, b.y, b.width, b.height)
            });
            println!(
                "{}{} — {what}{flags}{bounds}",
                "  ".repeat(depth),
                layer.name
            );
            if let LayerKind::Group(g) = &layer.kind {
                print(&g.children, depth + 1);
            }
        }
    }
    print(&doc.layers, 0);
    if !doc.warnings.is_empty() {
        println!("\nNot carried over exactly:");
        for w in &doc.warnings {
            println!(
                "  {:?} {}: {}",
                w.severity,
                w.layer_path.as_deref().unwrap_or("(file)"),
                w.message
            );
        }
    }
}
