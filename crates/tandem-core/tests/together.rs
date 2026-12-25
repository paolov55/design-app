//! 3D, brushes on lines and tables, carried through copy, symbols, a copied
//! format and the file.

use tandem_core::props::{Brush, LineStyle, ThreeD, Tip, Value};
use tandem_core::table::parse;
use tandem_core::{
    Command, Document, FormatId, GroupId, LayerId, Rect, Scope, Table, TableFit, TableStyle,
    Target, TextEngine,
};

fn table(rows: &str) -> Table {
    Table {
        rows: parse(rows),
        header: true,
        style: TableStyle::Lines,
        fit: TableFit::Auto,
        color: None,
        text_color: None,
    }
}

fn run(doc: &mut Document, format: FormatId, command: Command) -> Vec<LayerId> {
    let target = Target {
        format,
        scope: Scope::All,
    };
    command.apply(doc, target).unwrap()
}

fn rects(doc: &Document, group: GroupId, format: FormatId) -> Vec<Rect> {
    let members = doc.group_members(group);
    let at = |id| doc.layer(id).unwrap().placements[&format].rect;
    members.into_iter().map(at).collect()
}

fn design() -> (Document, FormatId, GroupId) {
    let mut doc = Document::new_social();
    let feed = doc.formats[0].id;
    let made = run(
        &mut doc,
        feed,
        Command::AddTable {
            table: table("Plan | Price\nPro | 59"),
            rect: Rect::new(90.0, 300.0, 900.0, 500.0),
        },
    );
    let group = doc.table_of(made[0]).unwrap();
    (doc, feed, group)
}

#[test]
fn a_pasted_table_is_its_own_table_with_its_looks() {
    let (mut doc, feed, group) = design();
    let members = doc.group_members(group);
    let three = ThreeD {
        depth: 30.0,
        ..ThreeD::START
    };
    for &id in &members {
        doc.set_prop(id, feed, Scope::All, Value::ThreeD(three));
    }
    let clip = doc.copy(&members);
    let pasted = doc.paste(&clip, 40.0);
    let copy = doc.table_of(pasted[0]).unwrap();
    assert_ne!(copy, group);

    let before = rects(&doc, group, feed);
    let mut more = doc.table(copy).unwrap();
    more.rows.push(vec!["Team".into(), "99".into()]);
    run(
        &mut doc,
        feed,
        Command::EditTable {
            group: copy,
            table: more,
        },
    );
    assert_eq!(rects(&doc, group, feed), before, "the first is left alone");
    assert_eq!(doc.table(group).unwrap().rows.len(), 2);
    assert_eq!(doc.table(copy).unwrap().rows.len(), 3);
    for id in doc.group_members(copy) {
        assert_eq!(doc.layer(id).unwrap().shared.three_d, three);
    }

    // Into another design, where no format has the same id.
    let mut other = Document::new_social();
    let there = other.formats[1].id;
    let pasted = other.paste(&clip, 0.0);
    let copy = other.table_of(pasted[0]).unwrap();
    let same = other.table(copy).unwrap();
    run(
        &mut other,
        there,
        Command::EditTable {
            group: copy,
            table: same,
        },
    );
}

#[test]
fn a_table_keeps_its_room_in_a_copied_format() {
    let (mut doc, feed, group) = design();
    let new = run(&mut doc, feed, Command::DuplicateFormat { id: feed })[0];
    assert_eq!(rects(&doc, group, new), rects(&doc, group, feed));
    let mut more = doc.table(group).unwrap();
    more.rows.push(vec!["Team".into(), "99".into()]);
    run(&mut doc, feed, Command::EditTable { group, table: more });
    assert_eq!(rects(&doc, group, new), rects(&doc, group, feed));
}

#[test]
fn tables_and_brushes_survive_the_file_and_symbols() {
    let (mut doc, feed, group) = design();
    let members = doc.group_members(group);
    let brush = Brush::Scatter {
        tip: Tip::Star,
        spacing: 1.5,
        jitter: 0.4,
    };
    let line = LineStyle {
        brush,
        ..LineStyle::default()
    };
    doc.set_prop(members[0], feed, Scope::All, Value::Line(line));
    let saved = tandem_core::io::to_json(&doc).unwrap();
    let mut open = tandem_core::io::from_json(&saved).unwrap();
    assert_eq!(open.table(group), doc.table(group));
    assert_eq!(open.layer(members[0]).unwrap().shared.line, line);

    let symbol = open.make_symbol(&members, "Prices").unwrap();
    let placed = open.place_symbol(symbol, 60.0).unwrap();
    let copy = open.table_of(placed[0]).unwrap();
    let same = open.table(copy).unwrap();
    let edit = Command::EditTable {
        group: copy,
        table: same,
    };
    let target = Target {
        format: feed,
        scope: Scope::All,
    };
    // A table in a symbol is changed by detaching it first.
    assert!(edit.apply(&mut open, target).is_err());

    let mut text = TextEngine::bundled_only();
    for f in [open.formats[0].id, open.formats[1].id] {
        assert!(tandem_core::render::render_format(&open, f, &mut text, 0.25).is_some());
    }
}
