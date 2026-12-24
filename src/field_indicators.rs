use crate::{menu, theme::Palette};
use eframe::egui::{self, Color32, RichText, Ui};
use jacaplan_core::{
    FieldIndicators, FieldKind, FieldScope, IndicatorIcon, IndicatorOperand, IndicatorRule,
    IndicatorTest, Plan,
};

pub(super) fn glyph(icon: IndicatorIcon, palette: &Palette) -> (&'static str, Color32) {
    match icon {
        IndicatorIcon::GreenCircle => ("●", palette.saved),
        IndicatorIcon::AmberTriangle => ("▲", palette.unsaved),
        IndicatorIcon::RedSquare => ("■", palette.critical),
        IndicatorIcon::BlueDiamond => ("◆", palette.accent),
        IndicatorIcon::GreenCheck => ("✔", palette.saved),
        IndicatorIcon::RedCross => ("×", palette.critical),
        IndicatorIcon::GrayDash => ("—", palette.muted),
    }
}

pub(super) struct IndicatorDraft {
    enabled: bool,
    show_values: bool,
    rows: Vec<RuleDraft>,
    summaries: Option<Vec<RuleDraft>>,
    project: Option<Vec<RuleDraft>>,
    target: Target,
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Target {
    #[default]
    Rows,
    Summaries,
    Project,
}

#[derive(Clone, Default)]
struct RuleDraft {
    test: IndicatorTest,
    values: [String; 2],
    icon: IndicatorIcon,
}

impl From<&IndicatorRule> for RuleDraft {
    fn from(rule: &IndicatorRule) -> Self {
        let mut draft = Self {
            test: rule.test,
            icon: rule.icon,
            ..Self::default()
        };
        for (text, operand) in draft.values.iter_mut().zip(&rule.values) {
            *text = operand.edit_text();
        }
        draft
    }
}

impl IndicatorDraft {
    pub(super) fn new(indicators: Option<&FieldIndicators>) -> Self {
        let convert =
            |rules: &[IndicatorRule]| rules.iter().map(RuleDraft::from).collect::<Vec<_>>();
        Self {
            enabled: indicators.is_some(),
            show_values: indicators.is_none_or(|rules| rules.show_values),
            rows: indicators.map_or_else(Vec::new, |rules| convert(&rules.tasks)),
            summaries: indicators
                .and_then(|rules| rules.summaries.as_deref())
                .map(convert),
            project: indicators
                .and_then(|rules| rules.project.as_deref())
                .map(convert),
            target: Target::Rows,
        }
    }

    pub(super) fn value(
        &self,
        plan: &Plan,
        scope: FieldScope,
        kind: FieldKind,
    ) -> Result<Option<FieldIndicators>, String> {
        if !self.enabled {
            return Ok(None);
        }
        let rules = |drafts: &[RuleDraft], name| {
            drafts
                .iter()
                .enumerate()
                .map(|(index, draft)| {
                    let values = draft.values[..draft.test.arity()]
                        .iter()
                        .map(|text| IndicatorOperand::parse(plan, scope, kind, text))
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|error| format!("{name}, rule {}. {error}", index + 1))?;
                    Ok(IndicatorRule {
                        test: draft.test,
                        values,
                        icon: draft.icon,
                    })
                })
                .collect::<Result<Vec<_>, String>>()
        };
        Ok(Some(FieldIndicators {
            tasks: rules(&self.rows, "Detail rows")?,
            summaries: self
                .summaries
                .as_deref()
                .map(|draft| rules(draft, "Task summaries"))
                .transpose()?,
            project: self
                .project
                .as_deref()
                .map(|draft| rules(draft, "Project summary"))
                .transpose()?,
            show_values: self.show_values,
        }))
    }

    pub(super) fn show(&mut self, ui: &mut Ui, scope: FieldScope, kind: FieldKind) {
        ui.heading("Graphical indicators");
        ui.checkbox(&mut self.enabled, "Show indicators in cells");
        if !self.enabled {
            return;
        }
        if scope == FieldScope::Task {
            ui.horizontal(|ui| {
                for (target, label) in [
                    (Target::Rows, "Task rows"),
                    (Target::Summaries, "Summary rows"),
                    (Target::Project, "Project summary"),
                ] {
                    if menu::toggle(ui, label, target == self.target).clicked() {
                        self.target = target;
                    }
                }
            });
        }

        let rules = match self.target {
            Target::Rows => Some(&mut self.rows),
            target => {
                let (own, source, label) = if target == Target::Summaries {
                    (&mut self.summaries, &self.rows, "Use task row rules")
                } else {
                    (
                        &mut self.project,
                        self.summaries.as_ref().unwrap_or(&self.rows),
                        "Use summary row rules",
                    )
                };
                let mut inherits = own.is_none();
                if ui.checkbox(&mut inherits, label).changed() {
                    *own = if inherits { None } else { Some(source.clone()) };
                }
                own.as_mut()
            }
        };
        let Some(rules) = rules else { return };
        ui.label(RichText::new("The first matching rule sets the indicator.").weak());
        let mut remove = None;
        let mut swap = None;
        let count = rules.len();
        egui::ScrollArea::vertical()
            .max_height(270.0)
            .show(ui, |ui| {
                for (index, rule) in rules.iter_mut().enumerate() {
                    ui.push_id(("indicator", index), |ui| {
                        if !rule.test.supports(kind) {
                            rule.test = IndicatorTest::Equals;
                        }
                        ui.horizontal(|ui| {
                            menu::combo("test")
                                .selected_text(rule.test.label())
                                .show_ui(ui, |ui| {
                                    for test in IndicatorTest::ALL
                                        .into_iter()
                                        .filter(|test| test.supports(kind))
                                    {
                                        ui.selectable_value(&mut rule.test, test, test.label());
                                    }
                                });
                            let palette = Palette::ui(ui);
                            let icon_text = |icon: IndicatorIcon| {
                                let (mark, color) = glyph(icon, palette);
                                RichText::new(format!("{mark} {}", icon.label())).color(color)
                            };
                            menu::combo("icon")
                                .selected_text(icon_text(rule.icon))
                                .show_ui(ui, |ui| {
                                    for icon in IndicatorIcon::ALL {
                                        ui.selectable_value(&mut rule.icon, icon, icon_text(icon));
                                    }
                                });
                            if ui
                                .add_enabled(index > 0, egui::Button::new("↑"))
                                .on_hover_text("Move rule up")
                                .clicked()
                            {
                                swap = Some((index, index - 1));
                            }
                            if ui
                                .add_enabled(index + 1 < count, egui::Button::new("↓"))
                                .on_hover_text("Move rule down")
                                .clicked()
                            {
                                swap = Some((index, index + 1));
                            }
                            if menu::command(ui, "Remove", true).clicked() {
                                remove = Some(index);
                            }
                        });
                        for (slot, label) in ["Value or [Field]", "Upper value or [Field]"]
                            .into_iter()
                            .take(rule.test.arity())
                            .enumerate()
                        {
                            ui.add(
                                egui::TextEdit::singleline(&mut rule.values[slot])
                                    .desired_width(255.0)
                                    .hint_text(label),
                            );
                        }
                        ui.separator();
                    });
                }
            });
        if let Some(index) = remove {
            rules.remove(index);
        } else if let Some((from, to)) = swap {
            rules.swap(from, to);
        }
        if menu::command(ui, "Add rule", true).clicked() {
            rules.push(RuleDraft::default());
        }
    }
}
