//! Collects warnings while an importer runs.

use crate::types::{Severity, Warning};
use std::collections::HashSet;

/// Upper bound on stored warnings, so that a pathological file cannot fill
/// memory with them.
const MAX_WARNINGS: usize = 1000;

#[derive(Default)]
pub(crate) struct Report {
    warnings: Vec<Warning>,
    seen: HashSet<(String, Option<u32>)>,
}

/// The layer a warning is about.
#[derive(Clone, Copy)]
pub(crate) struct At<'a> {
    pub id: u32,
    pub path: &'a str,
}

impl Report {
    /// Records a problem once per (`code`, layer).
    pub fn add(
        &mut self,
        severity: Severity,
        code: &str,
        at: Option<At<'_>>,
        message: impl Into<String>,
    ) {
        let key = (code.to_string(), at.map(|a| a.id));
        if self.warnings.len() >= MAX_WARNINGS || !self.seen.insert(key) {
            return;
        }
        self.warnings.push(Warning {
            severity,
            code: code.to_string(),
            layer_id: at.map(|a| a.id),
            layer_path: at.map(|a| a.path.to_string()),
            message: message.into(),
        });
    }

    pub fn dropped(&mut self, code: &str, at: Option<At<'_>>, message: impl Into<String>) {
        self.add(Severity::Dropped, code, at, message);
    }

    pub fn rasterized(&mut self, code: &str, at: Option<At<'_>>, message: impl Into<String>) {
        self.add(Severity::Rasterized, code, at, message);
    }

    pub fn approximated(&mut self, code: &str, at: Option<At<'_>>, message: impl Into<String>) {
        self.add(Severity::Approximated, code, at, message);
    }

    /// How many things have been left out so far.
    pub fn losses(&self) -> usize {
        let lost = |w: &&Warning| w.severity == Severity::Dropped;
        self.warnings.iter().filter(lost).count()
    }

    pub fn finish(self) -> Vec<Warning> {
        self.warnings
    }
}
