//! Arbitration after a rule has passed its domain matcher. Owns the winning
//! priority band, stable evidence order, and whether that band has one target.

pub(crate) enum RuleVerdict<T> {
    NoMatch,
    Unique(T),
    Conflict(Vec<T>),
}

pub(crate) struct RulePriority<T> {
    best: Option<i64>,
    leading: Vec<T>,
}

impl<T> RulePriority<T> {
    pub(crate) fn new() -> Self {
        Self {
            best: None,
            leading: Vec::new(),
        }
    }

    /// A lower number wins, but only after this candidate has matched. Skip
    /// the matcher entirely when a strictly weaker rule cannot affect the result.
    pub(crate) fn consider(&mut self, priority: i64, matched: impl FnOnce() -> Option<T>) {
        if self.best.is_some_and(|best| priority > best) {
            return;
        }
        let Some(evidence) = matched() else {
            return;
        };
        if self.best != Some(priority) {
            self.best = Some(priority);
            self.leading.clear();
        }
        self.leading.push(evidence);
    }

    pub(crate) fn finish<K: Eq>(
        mut self,
        rule_id: impl FnMut(&T) -> i64,
        target: impl Fn(&T) -> K,
    ) -> RuleVerdict<T> {
        self.leading.sort_by_key(rule_id);
        let Some(first) = self.leading.first() else {
            return RuleVerdict::NoMatch;
        };
        let leader = target(first);
        if self
            .leading
            .iter()
            .skip(1)
            .all(|rule| target(rule) == leader)
        {
            RuleVerdict::Unique(self.leading.swap_remove(0))
        } else {
            RuleVerdict::Conflict(self.leading)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{RulePriority, RuleVerdict};

    #[test]
    fn unmatched_stronger_rules_do_not_displace_a_match() {
        let mut rules = RulePriority::new();
        rules.consider(i64::MAX, || Some((1, 5)));
        rules.consider(i64::MIN, || None);
        rules.consider(i64::MIN + 1, || Some((9, 6)));
        rules.consider(i64::MAX, || panic!("weaker matcher must not run"));
        rules.consider(i64::MIN + 1, || Some((3, 6)));
        assert!(matches!(
            rules.finish(|r| r.0, |r| r.1),
            RuleVerdict::Unique((3, 6))
        ));
    }

    #[test]
    fn rule_id_orders_evidence_but_cannot_break_target_conflicts() {
        let mut rules = RulePriority::new();
        rules.consider(-1, || Some((9, 1)));
        rules.consider(-1, || Some((5, 2)));
        rules.consider(-1, || Some((5, 3)));
        match rules.finish(|r| r.0, |r| r.1) {
            RuleVerdict::Conflict(evidence) => assert_eq!(evidence, [(5, 2), (5, 3), (9, 1)]),
            _ => panic!("distinct targets must conflict"),
        }
    }
}
