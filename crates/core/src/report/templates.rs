use super::*;

impl ReportTemplate {
    pub const CATEGORIES: &'static [&'static str] = &[
        "Delivery review",
        "Budget review",
        "Work and capacity",
        "Build your own",
    ];

    pub fn category(self) -> &'static str {
        match self {
            Self::Overview
            | Self::Upcoming
            | Self::Milestones
            | Self::Critical
            | Self::Late
            | Self::Slipping => "Delivery review",
            Self::Burndown | Self::WorkOverview | Self::Resources | Self::Overallocated => {
                "Work and capacity"
            }
            Self::Cost
            | Self::Procurement
            | Self::CashFlow
            | Self::CostOverruns
            | Self::EarnedValue
            | Self::ResourceCost
            | Self::TaskCost => "Budget review",
            Self::Blank | Self::Chart | Self::Table | Self::Comparison => "Build your own",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Burndown => "Follow the work and tasks still outstanding against the saved plan.",
            Self::Overview => "See the finish forecast and what needs attention before delivery.",
            Self::Upcoming => {
                "Prepare a weekly review of work recorded, due dates and next starts."
            }
            Self::WorkOverview => "Find the phases carrying most of the remaining work.",
            Self::Cost => {
                "Review project costs including purchases. The phase table covers task costs only."
            }
            Self::Procurement => {
                "Track the procurement budget, commitments, receipts and forecast variance."
            }
            Self::CostOverruns => "Find task and resource actuals that have passed their budget.",
            Self::CashFlow => {
                "Compare phase costs and review the project budget including procurement on page two."
            }
            Self::EarnedValue => "Compare planned value, earned value and actual cost over time.",
            Self::ResourceCost => "See who or what accounts for the forecast cost.",
            Self::TaskCost => "Compare the cost of each phase against its saved baseline.",
            Self::Resources => {
                "Review recorded and remaining work for assigned people and equipment."
            }
            Self::Overallocated => {
                "Find the work still assigned to resources that exceed capacity."
            }
            Self::Critical => "Review the chain driving delivery and its available slack.",
            Self::Late => "Find tasks whose progress trails the schedule at the status date.",
            Self::Milestones => "Review the dates and completion state of delivery checkpoints.",
            Self::Slipping => "Find task finishes that moved past their saved baseline dates.",
            Self::Blank => "Place the sections you need on an empty page.",
            Self::Chart => "Choose the measures and presentation for a work chart.",
            Self::Table => "Choose the task rows and columns for a briefing table.",
            Self::Comparison => "Configure two work charts for separate views of the plan.",
        }
    }

    pub fn create(self, name: String) -> Report {
        use ReportAccent::*;
        use ReportField as Field;
        use ReportMetric as Metric;
        use ReportSeries as Series;
        use ReportSource as Source;
        use ReportTimeData as Time;

        let top = ReportOutline::ThroughLevel(1);
        let cost_fields = &[
            Field::Name,
            Field::Cost,
            Field::ActualCost,
            Field::RemainingCost,
            Field::BaselineCost,
            Field::CostVariance,
        ];
        let blocks = match self {
            Self::Burndown => vec![
                time_chart(Time::WorkBurndown, (0, 0, 24, 9)),
                time_chart(Time::TaskBurndown, (0, 9, 24, 8)),
            ],
            Self::Overview => vec![
                metric(0, Blue, Metric::Tasks),
                metric(8, Teal, Metric::ProjectCompletion),
                metric(16, Violet, Metric::Finish),
                chart(Series::PhaseProgress, (0, 3, 24, 6)),
                table(
                    "Upcoming milestones",
                    Source::UpcomingMilestones,
                    (0, 9, 12, 8),
                ),
                table("Late tasks", Source::LateTasks, (12, 9, 12, 8)),
            ],
            Self::Upcoming => vec![
                table(
                    "Work done this week",
                    Source::ActualWorkThisWeek,
                    (0, 0, 24, 6),
                ),
                ordered_table(
                    "Open tasks due",
                    Source::OpenDueTasks,
                    (0, 6, 24, 6),
                    Field::Finish,
                ),
                ordered_table(
                    "Starting next week",
                    Source::NextWeek,
                    (0, 12, 24, 5),
                    Field::Start,
                ),
            ],
            Self::WorkOverview => vec![
                time_chart(Time::WorkBurndown, (0, 0, 24, 9)),
                table_options(
                    "Work by phase",
                    Source::Tasks,
                    (0, 9, 24, 8),
                    &[
                        Field::Name,
                        Field::Work,
                        Field::ActualWork,
                        Field::RemainingWork,
                        Field::BaselineWork,
                        Field::WorkVariance,
                        Field::WorkCompletion,
                        Field::Progress,
                    ],
                    top,
                ),
            ],
            Self::Milestones => vec![
                metric(0, Blue, Metric::OpenMilestones),
                metric(8, Violet, Metric::Finish),
                chart(Series::MilestoneStatus, (16, 0, 8, 7)),
                table("Milestone dates", Source::Milestones, (0, 7, 24, 10)),
            ],
            Self::Cost => vec![
                metric(0, Blue, Metric::Cost),
                metric(8, Teal, Metric::ActualCost),
                metric(16, Violet, Metric::RemainingCost),
                chart_over_time(
                    "Project costs over time",
                    (0, 3, 24, 8),
                    ReportTimeChart {
                        measures: vec![
                            ReportTimeMeasure::ScheduledCost,
                            ReportTimeMeasure::ActualCost,
                            ReportTimeMeasure::RemainingCost,
                            ReportTimeMeasure::CumulativeCost,
                            ReportTimeMeasure::CumulativeBaselineCost,
                        ],
                        ..ReportTimeChart::new(Time::CashFlow)
                    },
                ),
                table_options(
                    "Cost by phase",
                    Source::Tasks,
                    (0, 11, 24, 6),
                    &[
                        Field::Name,
                        Field::Cost,
                        Field::ActualCost,
                        Field::RemainingCost,
                        Field::BaselineCost,
                        Field::CostVariance,
                        Field::Progress,
                    ],
                    top,
                ),
            ],
            Self::Procurement => {
                let mut blocks = Vec::new();
                for (row, values) in [
                    [
                        Metric::ProcurementForecast,
                        Metric::ProcurementBaseline,
                        Metric::ProcurementVariance,
                    ],
                    [
                        Metric::ProcurementScheduled,
                        Metric::ProcurementCommitted,
                        Metric::ProcurementActual,
                    ],
                    [Metric::Purchased, Metric::Received, Metric::Cost],
                ]
                .into_iter()
                .enumerate()
                {
                    for (column, value) in values.into_iter().enumerate() {
                        let mut card =
                            metric(column as u8 * 8, [Blue, Teal, Violet][column], value);
                        card.bounds.y = row as u8 * 3;
                        if value == Metric::Cost {
                            card.title = "Project forecast".into();
                        }
                        blocks.push(card);
                    }
                }
                blocks.push(chart_over_time(
                    "Procurement spend over time",
                    (0, 9, 24, 8),
                    ReportTimeChart {
                        costs: ReportCostScope::Procurement,
                        measures: vec![
                            ReportTimeMeasure::CumulativeCost,
                            ReportTimeMeasure::CumulativeActualCost,
                            ReportTimeMeasure::CumulativeBaselineCost,
                        ],
                        ..ReportTimeChart::new(Time::CashFlow)
                    },
                ));
                blocks
            }
            Self::CashFlow => vec![
                phase_cost_chart(
                    ReportTimeMeasure::ScheduledCost,
                    "Scheduled cost by phase",
                    (0, 0, 24, 9),
                ),
                phase_cost_chart(
                    ReportTimeMeasure::CumulativeCost,
                    "Cumulative cost by phase",
                    (0, 9, 24, 8),
                ),
            ],
            Self::EarnedValue => vec![
                time_chart(Time::EarnedValue, (0, 0, 24, 9)),
                time_chart(Time::EarnedVariance, (0, 9, 12, 8)),
                time_chart(Time::EarnedIndices, (12, 9, 12, 8)),
            ],
            Self::CostOverruns => vec![
                table_options(
                    "Task overruns",
                    Source::TaskOverruns,
                    (0, 0, 24, 9),
                    Source::TaskOverruns.default_fields(),
                    top,
                ),
                table("Resource overruns", Source::ResourceOverruns, (0, 9, 24, 8)),
            ],
            Self::ResourceCost => vec![
                resource_chart(
                    "Cost distribution",
                    Source::WorkAndMaterialResources,
                    (0, 0, 8, 17),
                    &[Field::Cost],
                ),
                table_options(
                    "Cost by resource",
                    Source::WorkAndMaterialResources,
                    (8, 0, 16, 17),
                    cost_fields,
                    ReportOutline::Detail,
                ),
            ],
            Self::TaskCost => vec![
                chart(Series::TaskCost, (0, 0, 8, 17)),
                table_options(
                    "Phase costs",
                    Source::Tasks,
                    (8, 0, 16, 17),
                    cost_fields,
                    top,
                ),
            ],
            Self::Resources => vec![
                metric(0, Blue, Metric::AssignedWorkResources),
                metric(8, Amber, Metric::Overallocated),
                metric(16, Teal, Metric::Work),
                resource_chart(
                    "Work by person",
                    Source::AssignedWorkResources,
                    (0, 3, 10, 14),
                    &[Field::ActualWork, Field::RemainingWork],
                ),
                table(
                    "Resource work",
                    Source::AssignedWorkResources,
                    (10, 3, 14, 14),
                ),
            ],
            Self::Overallocated => vec![
                metric(0, Amber, Metric::Overallocated),
                table(
                    "Overallocated resources",
                    Source::Overallocated,
                    (0, 3, 24, 14),
                ),
            ],
            Self::Critical => vec![
                metric(0, Amber, Metric::Critical),
                table_options(
                    "Critical path",
                    Source::Critical,
                    (0, 3, 24, 14),
                    &[
                        Field::Name,
                        Field::Start,
                        Field::Finish,
                        Field::Progress,
                        Field::Slack,
                    ],
                    ReportOutline::Detail,
                ),
            ],
            Self::Late => vec![table("Late tasks", Source::LateTasks, (0, 0, 24, 17))],
            Self::Slipping => vec![table(
                "Finish dates compared with baseline",
                Source::SlippingTasks,
                (0, 0, 24, 17),
            )],
            Self::Blank => Vec::new(),
            Self::Chart => vec![work_chart((0, 0, 24, 17))],
            Self::Table => vec![table("Tasks", Source::Tasks, (0, 0, 24, 17))],
            Self::Comparison => vec![work_chart((0, 0, 12, 17)), work_chart((12, 0, 12, 17))],
        };
        let mut pages = vec![ReportPage { blocks }];
        if self == Self::CashFlow {
            pages.push(ReportPage {
                blocks: vec![
                    metric(0, Blue, Metric::Cost),
                    metric(8, Teal, Metric::ProjectBudget),
                    metric(16, Violet, Metric::ProjectVariance),
                    chart_over_time(
                        "Project budget including procurement",
                        (0, 3, 24, 7),
                        ReportTimeChart {
                            measures: vec![
                                ReportTimeMeasure::CumulativeCost,
                                ReportTimeMeasure::CumulativeBaselineCost,
                                ReportTimeMeasure::CumulativeActualCost,
                            ],
                            ..ReportTimeChart::new(Time::CashFlow)
                        },
                    ),
                    chart_over_time(
                        "Procurement by period",
                        (0, 10, 24, 7),
                        ReportTimeChart {
                            costs: ReportCostScope::Procurement,
                            measures: vec![
                                ReportTimeMeasure::ScheduledCost,
                                ReportTimeMeasure::BaselineCost,
                                ReportTimeMeasure::ActualCost,
                            ],
                            ..ReportTimeChart::new(Time::CashFlow)
                        },
                    ),
                ],
            });
        }
        Report {
            name,
            pages,
            setup: ReportPageSetup::default(),
        }
    }
}

type Bounds = (u8, u8, u8, u8);

fn block(title: &str, bounds: Bounds, accent: ReportAccent, content: ReportContent) -> ReportBlock {
    let (x, y, width, height) = bounds;
    ReportBlock {
        title: title.into(),
        bounds: ReportBounds::new(x, y, width, height),
        accent,
        content,
        appearance: ReportAppearance::default(),
    }
}

fn metric(x: u8, accent: ReportAccent, metric: ReportMetric) -> ReportBlock {
    block(
        metric.label(),
        (x, 0, 8, 3),
        accent,
        ReportContent::Metric {
            metric,
            baseline: 0,
        },
    )
}

fn chart(series: ReportSeries, bounds: Bounds) -> ReportBlock {
    block(
        series.label(),
        bounds,
        ReportAccent::Teal,
        ReportContent::chart(series),
    )
}

fn work_chart(bounds: Bounds) -> ReportBlock {
    block(
        "Work by phase",
        bounds,
        ReportAccent::Teal,
        ReportContent::work_chart(),
    )
}

fn time_chart(data: ReportTimeData, bounds: Bounds) -> ReportBlock {
    chart_over_time(data.label(), bounds, ReportTimeChart::new(data))
}

fn chart_over_time(title: &str, bounds: Bounds, chart: ReportTimeChart) -> ReportBlock {
    block(
        title,
        bounds,
        ReportAccent::Teal,
        ReportContent::TimeChart { chart },
    )
}

fn phase_cost_chart(measure: ReportTimeMeasure, title: &str, bounds: Bounds) -> ReportBlock {
    let mut chart = ReportTimeChart::new(ReportTimeData::CashFlow);
    chart.style = ReportChart::Column;
    chart.scope = ReportTimeScope::TopLevelTasks;
    chart.measures = vec![measure];
    let mut block = block(
        title,
        bounds,
        ReportAccent::Teal,
        ReportContent::TimeChart { chart },
    );
    block.appearance.chart.gridlines = true;
    block
}

fn table(title: &str, source: ReportSource, bounds: Bounds) -> ReportBlock {
    table_options(
        title,
        source,
        bounds,
        source.default_fields(),
        ReportOutline::Detail,
    )
}

fn ordered_table(
    title: &str,
    source: ReportSource,
    bounds: Bounds,
    field: ReportField,
) -> ReportBlock {
    let mut section = table(title, source, bounds);
    if let ReportContent::Table { query, .. } = &mut section.content {
        query.sort = Some(ReportOrder {
            field,
            descending: false,
        });
    }
    section
}

fn resource_chart(
    title: &str,
    source: ReportSource,
    bounds: Bounds,
    fields: &[ReportField],
) -> ReportBlock {
    block(
        title,
        bounds,
        ReportAccent::Teal,
        ReportContent::DataChart {
            source,
            category: ReportField::Name,
            fields: fields.to_vec(),
            query: ReportQuery {
                sort: Some(ReportOrder {
                    field: fields[0],
                    descending: true,
                }),
                ..ReportQuery::default()
            },
            style: if fields.len() > 1 {
                ReportChart::StackedBar
            } else {
                ReportChart::Bar
            },
            aggregation: ReportAggregation::Rows,
        },
    )
}

fn table_options(
    title: &str,
    source: ReportSource,
    bounds: Bounds,
    fields: &[ReportField],
    outline: ReportOutline,
) -> ReportBlock {
    block(
        title,
        bounds,
        ReportAccent::Blue,
        ReportContent::Table {
            source,
            fields: fields.to_vec(),
            skip: 0,
            query: ReportQuery {
                outline,
                ..ReportQuery::default()
            },
        },
    )
}
