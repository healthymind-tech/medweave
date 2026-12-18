//! QuestionnaireResponses against their Questionnaire
//! (`helios_fhir_validator::questionnaire`), as the HL7 validator judges them.
#![cfg(all(feature = "R4", feature = "fhirpath"))]

use async_trait::async_trait;
use helios_fhir::FhirVersion;
use helios_fhir_validator::fhirpath_effects::FhirPathConstraintEvaluator;
use helios_fhir_validator::{
    CodedValue, EffectHandlers, QuestionnaireSource, Severity, TerminologyError,
    TerminologyProvider, ValidationOptions, Validator, packs,
};
use serde_json::{Value, json};

struct Stored(Value);

#[async_trait]
impl QuestionnaireSource for Stored {
    async fn questionnaire(&self, canonical: &str) -> Result<Option<Value>, String> {
        if canonical == "http://down" {
            return Err("the database is down".into());
        }
        Ok((self.0["url"] == canonical).then(|| self.0.clone()))
    }
}

/// Only the code `yes` is in the questionnaires' value sets; the core ones
/// take anything.
struct YesOnly;

#[async_trait]
impl TerminologyProvider for YesOnly {
    async fn validate_code(&self, vs: &str, coded: &CodedValue) -> Result<bool, TerminologyError> {
        if vs.starts_with("http://hl7.org/") {
            return Ok(true);
        }
        Ok(match coded {
            CodedValue::Code(c) => c == "yes",
            CodedValue::Coding(c) => c["code"] == "yes",
            CodedValue::CodeableConcept(_) => false,
        })
    }
}

/// The issues about the response's answers: `severity path: message`.
async fn issues(items: Value, response: Value) -> Vec<String> {
    let questionnaire = json!({
        "resourceType": "Questionnaire", "status": "active", "url": "http://q", "item": items
    });
    let mut resource = json!({
        "resourceType": "QuestionnaireResponse", "status": "completed", "questionnaire": "http://q"
    });
    for (k, v) in response.as_object().unwrap() {
        resource[k] = v.clone();
    }
    run(questionnaire, resource).await
}

async fn run(questionnaire: Value, resource: Value) -> Vec<String> {
    let evaluator = FhirPathConstraintEvaluator::new();
    let stored = Stored(questionnaire);
    let ignored = ["dom-6".to_string()];
    let handlers = EffectHandlers {
        constraints: Some(&evaluator),
        terminology: Some(&YesOnly),
        questionnaires: Some(&stored),
        suppress_constraints: &ignored,
        ..Default::default()
    };
    Validator::new(packs::core_registry(FhirVersion::R4))
        .validate(
            &resource,
            FhirVersion::R4,
            &ValidationOptions::default(),
            &handlers,
        )
        .await
        .into_iter()
        .filter(|e| !e.path.ends_with(".status"))
        .map(|e| {
            let severity = match e.severity {
                Severity::Error => "E",
                Severity::Warning => "W",
                Severity::Information => "I",
            };
            format!("{severity} {}: {}", e.path, e.message)
        })
        .collect()
}

fn answer(link: &str, value: Value) -> Value {
    json!({"item": [{"linkId": link, "answer": [value]}]})
}

#[tokio::test]
async fn a_response_that_follows_its_questionnaire_passes() {
    let items = json!([
        {"linkId": "g", "type": "group", "item": [
            {"linkId": "a", "type": "boolean", "required": true},
            {"linkId": "b", "type": "string", "maxLength": 3,
             "enableWhen": [{"question": "a", "operator": "=", "answerBoolean": true}]}
        ]},
        {"linkId": "c", "type": "choice", "answerValueSet": "http://vs"}
    ]);
    let response = json!({"item": [
        {"linkId": "g", "item": [
            {"linkId": "a", "answer": [{"valueBoolean": true}]},
            {"linkId": "b", "answer": [{"valueString": "血壓高"}]}
        ]},
        {"linkId": "c", "answer": [{"valueCoding": {"system": "http://s", "code": "yes"}}]}
    ]});
    assert_eq!(issues(items, response).await, Vec::<String>::new());
}

#[tokio::test]
async fn structure_is_checked() {
    let items = json!([
        {"linkId": "a", "type": "string", "required": true},
        {"linkId": "b", "type": "group", "item": [{"linkId": "c", "type": "integer"}]}
    ]);
    let found = issues(
        items,
        json!({"item": [
            {"linkId": "b", "item": [{"linkId": "c", "answer": [{"valueString": "1"}]}]},
            {"linkId": "nowhere", "answer": [{"valueString": "x"}]},
            {"linkId": "c", "answer": [{"valueInteger": 1}]}
        ]}),
    )
    .await;
    assert_eq!(
        found,
        [
            "E QuestionnaireResponse: LinkId 'nowhere' not found in questionnaire",
            "E QuestionnaireResponse: Structural Error: item with linkid c is in the wrong place",
            "E QuestionnaireResponse: No response answer found for required item 'a'",
            "E QuestionnaireResponse.item.0.item.0.answer.0.valueString: Answer value must be of the type integer not string",
        ]
    );
}

#[tokio::test]
async fn an_unfinished_response_may_lack_answers() {
    let found = issues(
        json!([{"linkId": "a", "type": "string", "required": true}]),
        json!({"status": "in-progress"}),
    )
    .await;
    assert_eq!(
        found,
        ["W QuestionnaireResponse: No response answer found for required item 'a'"]
    );
}

#[tokio::test]
async fn a_disabled_question_takes_no_answer_and_needs_none() {
    let items = json!([
        {"linkId": "a", "type": "integer"},
        {"linkId": "b", "type": "string", "required": true,
         "enableWhen": [{"question": "a", "operator": ">", "answerInteger": 5}]}
    ]);
    assert!(
        issues(items.clone(), answer("a", json!({"valueInteger": 3})))
            .await
            .is_empty()
    );
    let both = |a: i32| {
        json!({"item": [
            {"linkId": "a", "answer": [{"valueInteger": a}]},
            {"linkId": "b", "answer": [{"valueString": "x"}]}
        ]})
    };
    assert!(issues(items.clone(), both(6)).await.is_empty());
    assert_eq!(
        issues(items, both(3)).await,
        [
            "E QuestionnaireResponse.item.1: Item has answer, even though it is not enabled (item id = 'b')"
        ]
    );
}

#[tokio::test]
async fn a_repeated_group_is_judged_by_its_own_answers() {
    let items = json!([{"linkId": "g", "type": "group", "repeats": true, "item": [
        {"linkId": "a", "type": "boolean"},
        {"linkId": "b", "type": "string",
         "enableWhen": [{"question": "a", "operator": "=", "answerBoolean": true}]}
    ]}]);
    let group = |a: bool| {
        json!({"linkId": "g", "item": [
            {"linkId": "a", "answer": [{"valueBoolean": a}]},
            {"linkId": "b", "answer": [{"valueString": "x"}]}
        ]})
    };
    let found = issues(items, json!({"item": [group(true), group(false)]})).await;
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0].starts_with("E QuestionnaireResponse.item.1.item.1:"),
        "{found:?}"
    );
}

#[tokio::test]
async fn limits_on_a_value_are_checked() {
    let ext = |name: &str, key: &str, value: Value| json!({"url": format!("http://hl7.org/fhir/StructureDefinition/{name}"), key: value});
    let cases = [
        (
            json!({"type": "integer", "extension": [ext("minValue", "valueInteger", json!(5))]}),
            json!({"valueInteger": 4}),
            "The value 4 is less than the allowed minimum of 5",
        ),
        (
            json!({"type": "decimal", "extension": [ext("maxValue", "valueDecimal", json!(42.5))]}),
            json!({"valueDecimal": 42.51}),
            "The value 42.51 is greater than the allowed maximum of 42.5",
        ),
        (
            json!({"type": "decimal", "extension": [ext("maxDecimalPlaces", "valueInteger", json!(1))]}),
            json!({"valueDecimal": 1.25}),
            "The value 1.25 has too many decimal places (limit = 1)",
        ),
        (
            json!({"type": "date", "extension": [ext("maxValue", "valueDate", json!("2026-01-31"))]}),
            json!({"valueDate": "2026-02-01"}),
            "The value 2026-02-01 is greater than the allowed maximum of 2026-01-31",
        ),
        (
            json!({"type": "string", "extension": [ext("regex", "valueString", json!("[A-Z][0-9]{9}"))]}),
            json!({"valueString": "A12345678"}),
            "The answer 'A12345678' does not conform to the required regex '[A-Z][0-9]{9}'",
        ),
        (
            json!({"type": "choice", "answerValueSet": "http://vs"}),
            json!({"valueCoding": {"system": "http://s", "code": "no"}}),
            "The code 'no' in the system 'http://s' is not in the options value set (http://vs) specified by the questionnaire",
        ),
        (
            json!({"type": "choice", "answerOption": [{"valueCoding": {"system": "http://s", "code": "x"}}]}),
            json!({"valueCoding": {"system": "http://s", "code": "y"}}),
            "The code http://s::y is not in the set of permitted values",
        ),
        (
            json!({"type": "quantity", "extension": [{
                "url": "http://hl7.org/fhir/uv/sdc/StructureDefinition/sdc-questionnaire-maxQuantity",
                "valueQuantity": {"value": 2, "unit": "g", "system": "http://unitsofmeasure.org", "code": "g"}
            }]}),
            json!({"valueQuantity": {"value": 2500, "unit": "mg", "system": "http://unitsofmeasure.org", "code": "mg"}}),
            "The quantity 2500 mg (UCUM#mg) is greater than the allowed maximum of 2 g (UCUM#g)",
        ),
    ];
    for (mut item, value, message) in cases {
        item["linkId"] = json!("x");
        let found = issues(json!([item]), answer("x", value)).await;
        assert!(
            found.len() == 1 && found[0].starts_with("E ") && found[0].ends_with(message),
            "{message}: {found:?}"
        );
    }
}

#[tokio::test]
async fn expressions_enable_and_constrain() {
    let fhirpath = |e: &str| json!({"language": "text/fhirpath", "expression": e});
    let enable = |e: &str| {
        json!([
            {"linkId": "a", "type": "integer"},
            {"linkId": "b", "type": "string", "extension": [{
                "url": "http://hl7.org/fhir/uv/sdc/StructureDefinition/sdc-questionnaire-enableWhenExpression",
                "valueExpression": fhirpath(e)
            }]}
        ])
    };
    let response = json!({"item": [
        {"linkId": "a", "answer": [{"valueInteger": 3}]},
        {"linkId": "b", "answer": [{"valueString": "x"}]}
    ]});
    let a = "%resource.item.where(linkId='a').answer.value";
    assert!(
        issues(enable(&format!("{a} = 3")), response.clone())
            .await
            .is_empty()
    );
    let found = issues(enable(&format!("{a} > 3")), response.clone()).await;
    assert!(
        found.len() == 1 && found[0].contains("not enabled"),
        "{found:?}"
    );
    // What cannot be evaluated is said, not passed over.
    let found = issues(enable("%patient.active"), response.clone()).await;
    assert!(
        found.len() == 1 && found[0].starts_with("W ") && found[0].contains("%patient"),
        "{found:?}"
    );

    let constrained = |e: &str| {
        json!([{"linkId": "a", "type": "integer", "extension": [{
            "url": "http://hl7.org/fhir/StructureDefinition/targetConstraint",
            "extension": [
                {"url": "key", "valueId": "c1"},
                {"url": "severity", "valueCode": "error"},
                {"url": "human", "valueString": "too high"},
                {"url": "expression", "valueExpression": fhirpath(e)}
            ]
        }]}])
    };
    let response = answer("a", json!({"valueInteger": 3}));
    assert!(
        issues(constrained("answer.value < 4"), response.clone())
            .await
            .is_empty()
    );
    assert_eq!(
        issues(constrained("answer.value < 3"), response).await,
        ["E QuestionnaireResponse.item.0: The questionnaire's constraint c1 is not met: too high"]
    );
}

#[tokio::test]
async fn a_questionnaire_that_is_not_found_is_said() {
    let response = |url: &str| json!({"resourceType": "QuestionnaireResponse", "status": "completed", "questionnaire": url});
    let q = json!({"resourceType": "Questionnaire", "status": "active", "url": "http://q"});
    for (url, part) in [
        (
            "http://other",
            "The questionnaire 'http://other' could not be resolved",
        ),
        ("http://down", "the database is down"),
    ] {
        let found = run(q.clone(), response(url)).await;
        assert!(
            found.len() == 1 && found[0].starts_with("W ") && found[0].contains(part),
            "{found:?}"
        );
    }
    let found = run(
        q,
        json!({"resourceType": "QuestionnaireResponse", "status": "completed"}),
    )
    .await;
    assert!(found.len() == 1 && found[0].starts_with("I "), "{found:?}");
}

#[tokio::test]
async fn a_questionnaire_in_the_same_bundle_is_used() {
    let bundle = json!({"resourceType": "Bundle", "type": "collection", "entry": [
        {"fullUrl": "urn:uuid:8f3b1bd2-3e0a-4e3c-9d0b-2f4d1c9b7a01", "resource": {
            "resourceType": "Questionnaire", "status": "active", "url": "http://mine",
            "item": [{"linkId": "a", "type": "string", "required": true}]}},
        {"fullUrl": "urn:uuid:8f3b1bd2-3e0a-4e3c-9d0b-2f4d1c9b7a02", "resource": {
            "resourceType": "QuestionnaireResponse", "status": "completed", "questionnaire": "http://mine"}}
    ]});
    assert_eq!(
        run(json!({}), bundle).await,
        ["E Bundle.entry.1.resource: No response answer found for required item 'a'"]
    );
}

#[tokio::test]
async fn enable_when_of_a_questionnaire_is_checked() {
    let q = |items: Value| json!({"resourceType": "Questionnaire", "status": "active", "url": "http://q", "item": items});
    let on = |question: &str| json!([{"question": question, "operator": "exists", "answerBoolean": true}]);
    for (items, part) in [
        (
            json!([{"linkId": "a", "type": "string", "enableWhen": on("z")}]),
            "E Questionnaire.item.0: Unable to find an item with the linkId 'z'",
        ),
        (
            json!([{"linkId": "a", "type": "string", "enableWhen": on("a")}]),
            "E Questionnaire.item.0: Target for this question enableWhen can't reference itself",
        ),
        (
            json!([{"linkId": "a", "type": "group", "enableWhen": on("b"),
                "item": [{"linkId": "b", "type": "string"}]}]),
            "E Questionnaire.item.0: Questions with an enableWhen cannot refer to an inner question",
        ),
        (
            json!([{"linkId": "a", "type": "string", "enableWhen": on("b")}, {"linkId": "b", "type": "string"}]),
            "W Questionnaire.item.0: The target of this enableWhen rule (b) comes after",
        ),
    ] {
        let mut found = run(json!({}), q(items.clone())).await;
        // The rules on authoring are off unless asked for.
        found.retain(|f| f.contains("enableWhen"));
        assert!(found.is_empty(), "{found:?}");
        let evaluator = FhirPathConstraintEvaluator::new();
        let handlers = EffectHandlers {
            constraints: Some(&evaluator),
            resource_rules: true,
            ..Default::default()
        };
        let errors = Validator::new(packs::core_registry(FhirVersion::R4))
            .validate(
                &q(items),
                FhirVersion::R4,
                &ValidationOptions::default(),
                &handlers,
            )
            .await;
        assert!(
            errors.iter().any(|e| {
                let s = if e.severity == Severity::Error {
                    "E"
                } else {
                    "W"
                };
                format!("{s} {}: {}", e.path, e.message).starts_with(part)
            }),
            "{part}: {errors:?}"
        );
    }
}

/// R4 publishes que-7 and que-12 wrongly; they are read as the HL7 validator
/// reads them.
#[tokio::test]
async fn que_7_and_que_12_as_the_hl7_validator_reads_them() {
    let q = |conditions: Value, behavior: Option<&str>| {
        let mut item = json!({"linkId": "a", "type": "string", "enableWhen": conditions});
        if let Some(b) = behavior {
            item["enableBehavior"] = json!(b);
        }
        json!({"resourceType": "Questionnaire", "status": "active",
            "item": [{"linkId": "b", "type": "boolean"}, {"linkId": "c", "type": "boolean"}, item]})
    };
    let exists = |value: Value| {
        let mut c = json!({"question": "b", "operator": "exists"});
        c.as_object_mut()
            .unwrap()
            .extend(value.as_object().unwrap().clone());
        c
    };
    let failed = |q: Value| async move {
        run(json!({}), q)
            .await
            .into_iter()
            .filter(|f| f.contains("que-"))
            .collect::<Vec<_>>()
    };
    assert!(
        failed(q(json!([exists(json!({"answerBoolean": true}))]), None))
            .await
            .is_empty()
    );
    let found = failed(q(json!([exists(json!({"answerString": "x"}))]), None)).await;
    assert!(found.len() == 1 && found[0].contains("que-7"), "{found:?}");
    let two = json!([
        exists(json!({"answerBoolean": true})),
        exists(json!({"answerBoolean": false}))
    ]);
    let found = failed(q(two.clone(), None)).await;
    assert!(found.len() == 1 && found[0].contains("que-12"), "{found:?}");
    assert!(failed(q(two, Some("all"))).await.is_empty());
}

/// An expression on the whole response (the Finnish enableWhen extension),
/// and named variables used by a targetConstraint (HL7 test cases
/// `questionnaireResponse-enableWhenEx-test`, `targetconstraint-qr-noanswer`).
#[tokio::test]
async fn variables_and_whole_response_expressions() {
    let items = json!([
        {"linkId": "condition", "type": "boolean"},
        {"linkId": "enable-when", "type": "boolean", "extension": [{
            "url": "http://phr.kanta.fi/StructureDefinition/fiphr-ext-questionnaire-enablewhen",
            "valueString": "QuestionnaireResponse.descendants().where(linkId='condition').answer.value.ofType(boolean)"
        }]}
    ]);
    let response = |condition: bool| {
        json!({"item": [
            {"linkId": "condition", "answer": [{"valueBoolean": condition}]},
            {"linkId": "enable-when", "answer": [{"valueBoolean": false}]}
        ]})
    };
    assert!(issues(items.clone(), response(true)).await.is_empty());
    let found = issues(items, response(false)).await;
    assert!(
        found.len() == 1 && found[0].contains("not enabled"),
        "{found:?}"
    );

    let variable = |name: &str, e: &str| {
        json!({"url": "http://hl7.org/fhir/StructureDefinition/variable",
        "valueExpression": {"name": name, "language": "text/fhirpath", "expression": e}})
    };
    let constraint = |key: &str, e: &str| {
        json!({"url": "http://hl7.org/fhir/StructureDefinition/targetConstraint",
        "extension": [{"url": "key", "valueId": key}, {"url": "severity", "valueCode": "error"},
            {"url": "expression", "valueExpression": {"language": "text/fhirpath", "expression": e}}]})
    };
    let questionnaire = json!({"resourceType": "Questionnaire", "status": "active", "url": "http://q",
        "extension": [
            variable("v1", "QuestionnaireResponse.item.where(linkId='1').answer.first().valueBoolean"),
            variable("v2", "%v1.exists() and %v1 = true"),
            constraint("tc-1", "%v1 = true"),
            constraint("tc-2", "%v2 = true"),
            constraint("tc-q", "%questionnaire.url = 'http://q'")
        ],
        "item": [{"linkId": "1", "type": "boolean"}]});
    let qr = |answer: Option<bool>| {
        let mut r = json!({"resourceType": "QuestionnaireResponse", "status": "completed",
            "questionnaire": "http://q", "item": [{"linkId": "1"}]});
        if let Some(a) = answer {
            r["item"][0]["answer"] = json!([{"valueBoolean": a}]);
        }
        r
    };
    assert!(run(questionnaire.clone(), qr(Some(true))).await.is_empty());
    assert_eq!(
        run(questionnaire, qr(None)).await,
        [
            "E QuestionnaireResponse: The questionnaire's constraint tc-1 is not met: %v1 = true",
            "E QuestionnaireResponse: The questionnaire's constraint tc-2 is not met: %v2 = true",
        ]
    );
}

/// HL7 test cases `reference-invalid-resource-type-qr` and `url-value-qr`.
#[tokio::test]
async fn a_reference_to_no_resource_type_and_a_malformed_uuid() {
    let found = issues(
        json!([{"linkId": "r", "type": "reference"}]),
        answer(
            "r",
            json!({"valueReference": {"reference": "https://example.org/Chicken/example"}}),
        ),
    )
    .await;
    assert_eq!(
        found,
        [
            "E QuestionnaireResponse.item.0.answer.0.valueReference: The resource type Chicken in the reference https://example.org/Chicken/example is not valid"
        ]
    );
    assert!(
        issues(
            json!([{"linkId": "r", "type": "reference"}]),
            answer(
                "r",
                json!({"valueReference": {"reference": "Patient/example"}})
            ),
        )
        .await
        .is_empty()
    );
    let uri = |v: &str| answer("u", json!({"valueUri": v}));
    let item = json!([{"linkId": "u", "type": "url"}]);
    assert!(
        issues(
            item.clone(),
            uri("urn:uuid:c757873d-ec9a-4326-a141-556f43239520")
        )
        .await
        .is_empty()
    );
    for bad in [
        "urn:uuid:c757873d-ec9a-4326-a141-556f43239520asdf",
        "urn:uuid:C757873D-EC9A-4326-A141-556F43239520",
    ] {
        let found = issues(item.clone(), uri(bad)).await;
        assert!(
            found.len() == 1 && found[0].contains("UUIDs must be valid and lowercase"),
            "{found:?}"
        );
    }
}
