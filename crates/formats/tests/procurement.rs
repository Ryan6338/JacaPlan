mod support;

use jacaplan_core::{
    Command, Session, TaskId,
    procurement::{Details, Edit, ItemId},
};

fn part(name: &str, lead: &str, release: &[u32], requires: &[u32]) -> Details {
    Details {
        name: name.into(),
        part_number: "A<12>".into(),
        supplier: "Nuts & Bolts".into(),
        quantity: 2,
        price_cents: 1_250,
        price_estimated: false,
        planned_date: None,
        ordered_date: None,
        received_date: None,
        lead_time: lead.parse().unwrap(),
        predecessors: release.iter().copied().map(TaskId).collect(),
        required_by: requires.iter().copied().map(TaskId).collect(),
    }
}

fn add(s: &mut Session, parent: Option<u32>, details: Details) {
    let edit = match parent {
        Some(parent) => Edit::AddComponent {
            parent: ItemId(parent),
            details,
        },
        None => Edit::Add {
            after: None,
            details,
        },
    };
    s.execute(Command::Procurement(edit)).unwrap();
}

#[test]
fn usage_export_dates_procurement_and_balances_the_shared_project_budget() {
    use calamine::{DataType, Reader};
    use jacaplan_core::{Accrual, FixedCost};
    let mut s = support::sample();
    let start = s.plan().start;
    s.execute(Command::SetFixedCost {
        task: TaskId(2),
        cost: FixedCost {
            cents: 5000,
            accrual: Accrual::Start,
        },
    })
    .unwrap();
    let mut bearing = part("Shared bearing", "1d", &[], &[3, 5]);
    add(&mut s, None, bearing.clone());
    s.execute(Command::CaptureBaseline(start)).unwrap();
    bearing.price_cents = 1500;
    bearing.received_date = Some(start.succ_opt().unwrap());
    s.execute(Command::Procurement(Edit::Update {
        id: ItemId(1),
        details: bearing,
    }))
    .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("usage.xlsx");
    jacaplan_formats::usage_workbook::save(&path, s.plan(), s.schedule()).unwrap();
    let mut file = calamine::open_workbook_auto(&path).unwrap();
    let sheet = file.worksheet_range("Usage").unwrap();
    let rows: Vec<_> = sheet.rows().skip(1).collect();
    let total = |index: usize| {
        rows.iter()
            .filter_map(|row| row[index].as_f64())
            .sum::<f64>()
    };
    assert_eq!(total(16), 8000.);
    assert_eq!(total(17), 3000.);
    assert_eq!(total(18), 7500.);
    let row = rows
        .iter()
        .find(|row| row[0].get_string() == Some("Baseline procurement"))
        .unwrap();
    assert_eq!(row[8].as_date(), Some(start));
    assert_eq!(row[18].as_f64(), Some(2500.));
}
