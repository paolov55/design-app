//! Small helpers over the XML reader. Office files are matched by local name,
//! as the namespaces differ between the two editions of the format.

pub(super) type Node<'a> = roxmltree::Node<'a, 'a>;

pub(super) fn elements<'a>(node: Node<'a>) -> impl Iterator<Item = Node<'a>> {
    node.children().filter(|n| n.is_element())
}

pub(super) fn child<'a>(node: Node<'a>, name: &str) -> Option<Node<'a>> {
    elements(node).find(|n| n.tag_name().name() == name)
}

pub(super) fn path<'a>(node: Node<'a>, names: &[&str]) -> Option<Node<'a>> {
    names.iter().try_fold(node, |node, name| child(node, name))
}

pub(super) fn attr<'a>(node: Node<'a>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == name && a.namespace().is_none())
        .map(|a| a.value())
}

/// An attribute that names a relationship, such as `r:id` or `r:embed`.
pub(super) fn relation<'a>(node: Node<'a>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| {
            a.name() == name
                && a.namespace()
                    .is_some_and(|ns| ns.ends_with("relationships"))
        })
        .map(|a| a.value())
}

/// A whole or decimal number; anything else, or endless, is left out.
pub(super) fn number(node: Node<'_>, name: &str) -> Option<f64> {
    let value: f64 = attr(node, name)?.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

/// A share written in thousandths of a percent.
pub(super) fn share(node: Node<'_>, name: &str) -> Option<f64> {
    number(node, name).map(|v| v / 100_000.0)
}

pub(super) fn flag(value: &str) -> bool {
    matches!(value, "1" | "true" | "on")
}
