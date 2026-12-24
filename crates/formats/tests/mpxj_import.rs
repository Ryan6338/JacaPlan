use jacaplan_formats::mpxj_import;
use std::{fs, path::Path};

#[test]
fn rejects_other_extensions_before_starting_java() {
    assert!(
        mpxj_import::review_file(Path::new("sample.xml"))
            .err()
            .expect("extension must be rejected")
            .to_string()
            .contains(".mpp")
    );
}

#[test]
#[ignore = "requires Java, MPXJ and an externally supplied generated upstream MPP fixture"]
fn imports_generated_mpp_without_changing_it() {
    let input = std::path::PathBuf::from(std::env::var_os("JACAPLAN_SYNTHETIC_MPP").unwrap());
    let original = fs::read(&input).unwrap();
    let reviewed = mpxj_import::review_file(&input).unwrap();
    assert!(
        reviewed
            .value
            .tasks
            .iter()
            .any(|task| task.name == "Start is text")
    );
    jacaplan_core::Session::new(reviewed.value).unwrap();
    assert_eq!(fs::read(input).unwrap(), original);
}
