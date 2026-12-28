use super::*;

#[test]
fn parses_and_evaluates_lazy_typed_formulas_and_rollups() {
    let mut engine = FormulaEngine::default();
    engine
            .insert(
                "fixture_formula",
                "if(property(\"fixture_field\") == \"ready\", 1, 0) + count(tasks where property(\"task_done\") == true)",
            )
            .unwrap();
    let mut data = FormulaData {
        entity_id: "note".into(),
        today: "2026-12-07".into(),
        ..Default::default()
    };
    data.properties
        .insert("fixture_field".into(), FormulaValue::Text("ready".into()));
    data.collections.tasks.push(FormulaCandidate {
        entity_id: "t1".into(),
        properties: BTreeMap::from([("task_done".into(), FormulaValue::Bool(true))]),
        ..Default::default()
    });
    let result = engine.evaluate("fixture_formula", &data).unwrap();
    assert_eq!(result.value, FormulaValue::Number(2.0));
    assert!(result.diagnostics.is_empty());
}

#[test]
fn reports_cycles_null_errors_and_collection_limits_without_partial_counts() {
    let mut engine = FormulaEngine::default();
    engine.insert("a", "property(\"b\")").unwrap();
    engine.insert("b", "property(\"a\")").unwrap();
    let data = FormulaData {
        entity_id: "n".into(),
        ..Default::default()
    };
    let result = engine.evaluate_property("a", &data);
    assert_eq!(result.value, FormulaValue::Null);
    assert!(result.diagnostics.iter().any(|d| d.code == "formula_cycle"));
    assert!(FormulaProgram::compile("count(tasks where true)").is_ok());
    assert!(FormulaProgram::compile(&"x".repeat(MAX_BYTES + 1)).is_err());
}

#[test]
fn date_functions_use_iso_dates() {
    let mut engine = FormulaEngine::default();
    engine
        .insert("days", "days_between(\"2026-12-01\", today())")
        .unwrap();
    let data = FormulaData {
        today: "2026-12-07".into(),
        ..Default::default()
    };
    assert_eq!(
        engine.evaluate("days", &data).unwrap().value,
        FormulaValue::Number(6.0)
    );
}

#[test]
fn rejects_incompatible_if_branches_and_only_limits_nested_filters() {
    assert!(FormulaProgram::compile("if(true, 1, \"text\")").is_err());
    assert!(FormulaProgram::compile(
            "count(tasks where count(tasks where count(tasks where count(tasks where count(tasks where true == true) > 0) > 0) > 0) > 0) > 0)"
        )
        .is_err());
    assert!(FormulaProgram::compile(
            "count(tasks where true == true) + count(tasks where false == true) + count(tasks where null == true) + count(tasks where 1 == 1) + count(tasks where 2 == 2)"
        )
        .is_ok());
}

#[test]
fn rejects_deep_nesting_before_recursing_and_truncated_input_without_panicking() {
    let nested = format!("{}1{}", "(".repeat(2000), ")".repeat(2000));
    assert!(FormulaProgram::compile(&nested).is_err());
    assert!(FormulaProgram::compile(&"-".repeat(4000)).is_err());
    for source in [
        "count(",
        "count(ancestors(",
        "count(tasks where",
        "if(",
        "(1",
    ] {
        assert!(FormulaProgram::compile(source).is_err(), "{source}");
    }
}

#[test]
fn evaluates_quantifiers_closure_collections_and_empty_properties() {
    let mut engine = FormulaEngine::default();
    engine
        .insert(
            "child_count",
            "count(structural_children where property(\"fixture_flag\") == true)",
        )
        .unwrap();
    engine
        .insert(
            "has_ancestor",
            "any(ancestors(\"declared_relation\") where property(\"fixture_flag\") == true)",
        )
        .unwrap();
    engine
        .insert(
            "all_related",
            "all(related(declared_relation) where property(\"fixture_flag\") == true)",
        )
        .unwrap();
    engine
        .insert("empty", "is_empty(property(\"fixture_list\"))")
        .unwrap();

    let candidate = |id: &str, flag| FormulaCandidate {
        entity_id: id.into(),
        properties: BTreeMap::from([("fixture_flag".into(), FormulaValue::Bool(flag))]),
        ..Default::default()
    };
    let mut data = FormulaData {
        entity_id: "root".into(),
        properties: BTreeMap::from([("fixture_list".into(), FormulaValue::List(vec![]))]),
        ..Default::default()
    };
    data.collections.structural_children =
        vec![candidate("child-a", true), candidate("child-b", false)];
    data.collections.ancestors.insert(
        "declared_relation".into(),
        vec![candidate("ancestor", true)],
    );
    data.collections
        .related
        .insert("declared_relation".into(), vec![candidate("related", true)]);

    assert_eq!(
        engine.evaluate("child_count", &data).unwrap().value,
        FormulaValue::Number(1.0)
    );
    assert_eq!(
        engine.evaluate("has_ancestor", &data).unwrap().value,
        FormulaValue::Bool(true)
    );
    assert_eq!(
        engine.evaluate("all_related", &data).unwrap().value,
        FormulaValue::Bool(true)
    );
    assert_eq!(
        engine.evaluate("empty", &data).unwrap().value,
        FormulaValue::Bool(true)
    );
}

#[test]
fn keeps_unbound_relational_collection_unavailable_and_caps_each_collection_scan() {
    let mut engine = FormulaEngine::default();
    engine
        .insert(
            "unbound_collection_count",
            "count(relational_children where true)",
        )
        .unwrap();
    engine
        .insert("has_child", "any(structural_children where true)")
        .unwrap();
    let mut data = FormulaData {
        entity_id: "root".into(),
        ..Default::default()
    };
    let unavailable = engine.evaluate("unbound_collection_count", &data).unwrap();
    assert_eq!(unavailable.value, FormulaValue::Null);
    assert!(unavailable.diagnostics.is_empty());

    data.collections.structural_children = (0..=MAX_CELL_SCAN)
        .map(|index| FormulaCandidate {
            entity_id: format!("child-{index}"),
            ..Default::default()
        })
        .collect();
    let limited = engine.evaluate("has_child", &data).unwrap();
    assert_eq!(limited.value, FormulaValue::Null);
    assert_eq!(limited.diagnostics[0].code, "scan_limit");
}

#[test]
fn equality_between_different_types_is_null_with_a_type_error() {
    let mut data = FormulaData::default();
    data.properties
        .insert("text".into(), FormulaValue::Text("1".into()));
    for source in ["property(\"text\") == 1", "property(\"text\") != 1"] {
        let mut engine = FormulaEngine::default();
        engine.insert("f", source).unwrap();
        let result = engine.evaluate("f", &data).unwrap();
        assert_eq!(result.value, FormulaValue::Null, "{source}");
        assert_eq!(result.diagnostics[0].code, "type_error", "{source}");
    }
}

#[test]
fn rejects_invalid_static_operator_types_and_function_arity() {
    assert!(FormulaProgram::compile("1 and true").is_err());
    assert!(FormulaProgram::compile("if(1, 2, 3)").is_err());
    assert!(FormulaProgram::compile("today(\"extra\")").is_err());
    assert!(FormulaProgram::compile("days_between(1, 2)").is_err());
    assert!(FormulaProgram::compile("min()").is_err());
    assert!(FormulaProgram::compile("any(tasks where 3)").is_err());
}

#[test]
fn in_degree_is_not_a_formula_name() {
    let error = FormulaProgram::compile("in_degree").unwrap_err();
    assert_eq!(unknown_metric_name(&error), Some("in_degree"));
    FormulaProgram::compile("in_degree_distinct + in_edge_count").unwrap();
}

#[test]
fn a_flat_chain_too_deep_to_evaluate_does_not_compile() {
    assert!(FormulaProgram::compile(&["1"; 40].join("+")).is_err());
    assert!(FormulaProgram::compile(&["1"; 17].join("+")).is_ok());
}
