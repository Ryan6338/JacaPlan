use super::{Element, baseline, element, value};
use anyhow::{Context, Result, bail, ensure};
use jacaplan_core::{EarnedValueMethod, EarnedValueOptions, Plan, TaskId, TaskRules};

fn method(text: Option<&str>) -> Result<EarnedValueMethod> {
    match text {
        None | Some("0") => Ok(EarnedValueMethod::PercentComplete),
        Some("1") => Ok(EarnedValueMethod::PhysicalPercentComplete),
        Some(other) => bail!("Unsupported earned value method {other}"),
    }
}

pub(super) fn read_project(node: Element<'_, '_>) -> Result<EarnedValueOptions> {
    Ok(EarnedValueOptions {
        baseline_slot: value(node, "BaselineForEarnedValue")
            .map(baseline::slot)
            .transpose()?
            .unwrap_or_default(),
        default_method: method(
            value(node, "DefaultTaskEVMethod").or_else(|| value(node, "EarnedValueMethod")),
        )?,
    })
}

pub(super) fn read_task(node: Element<'_, '_>, rules: &mut TaskRules) -> Result<()> {
    rules.earned_value_method = method(value(node, "EarnedValueMethod"))?;
    if let Some(text) =
        value(node, "PhysicalPercentComplete").filter(|text| !text.eq_ignore_ascii_case("NA"))
    {
        let percent = text
            .parse::<u8>()
            .context("Invalid PhysicalPercentComplete")?;
        ensure!(
            percent <= 100,
            "PhysicalPercentComplete must be between 0 and 100"
        );
        rules.physical_percent_complete = Some(percent);
    }
    Ok(())
}

pub(super) fn code(method: EarnedValueMethod) -> u8 {
    u8::from(method == EarnedValueMethod::PhysicalPercentComplete)
}

pub(super) fn write_task(xml: &mut String, plan: &Plan, task: TaskId, summary: bool) {
    let (method, physical) = plan.task_earned_value(task);
    if let Some(percent) = physical {
        element(xml, 6, "PhysicalPercentComplete", percent);
    }
    if !method.is_default() || !summary && !plan.earned_value.default_method.is_default() {
        element(xml, 6, "EarnedValueMethod", code(method));
    }
}
