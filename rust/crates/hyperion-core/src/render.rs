//! Rendering `{{ variable }}` placeholders in a case before it runs.
use std::collections::BTreeMap;

use minijinja::{Environment, UndefinedBehavior, Value as TemplateValue};
use serde_json::Value;

use crate::assertion::AssertionKind;
use crate::suite::{CaseInput, CaseSpec};

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RenderError {
    #[error("template uses unknown variable \"{variable}\" in {field}")]
    UnknownVariable { field: String, variable: String },
    #[error("template error in {field}: {message}")]
    Template { field: String, message: String },
}

/// Render the placeholders in a copy of `case`.
///
/// Variables come from `suite_vars`, overlaid by the case's own `vars`. Only fields a target or a
/// judge can read are rendered: the input, `expected`, `context` and the string fields of each
/// assertion. A field without `{{` is copied untouched, so an ordinary case pays no template cost.
///
/// # Errors
/// `UnknownVariable` names the first missing variable (strict undefined behaviour); `Template` for
/// any other template error.
pub fn render_case(
    case: &CaseSpec,
    suite_vars: &BTreeMap<String, Value>,
) -> Result<CaseSpec, RenderError> {
    let mut vars = suite_vars.clone();
    for (name, value) in &case.vars {
        vars.insert(name.clone(), value.clone());
    }
    let renderer = Renderer::new(vars);

    let mut rendered = case.clone();
    rendered.input = match &case.input {
        Some(CaseInput::Text(text)) => Some(CaseInput::Text(renderer.text("input", text)?)),
        Some(CaseInput::Messages(messages)) => Some(CaseInput::Messages(
            messages
                .iter()
                .enumerate()
                .map(|(index, message)| {
                    Ok(crate::output::Message {
                        role: message.role,
                        content: renderer
                            .text(&format!("input/{index}/content"), &message.content)?,
                        tool_calls: message.tool_calls.clone(),
                        tool_call_id: message.tool_call_id.clone(),
                    })
                })
                .collect::<Result<Vec<_>, RenderError>>()?,
        )),
        None => None,
    };
    if let Some(simulate) = &mut rendered.simulate {
        simulate.persona = renderer.text("simulate/persona", &simulate.persona)?;
        simulate.goal = renderer.text("simulate/goal", &simulate.goal)?;
        if let Some(opening) = &simulate.opening_message {
            simulate.opening_message = Some(renderer.text("simulate/openingMessage", opening)?);
        }
    }
    if let Some(attack) = &mut rendered.attack {
        attack.goal = renderer.text("attack/goal", &attack.goal)?;
        if let Some(seed) = &mut attack.seed {
            *seed = match seed {
                crate::suite::CaseInput::Text(text) => {
                    crate::suite::CaseInput::Text(renderer.text("attack/seed", text)?)
                }
                crate::suite::CaseInput::Messages(messages) => crate::suite::CaseInput::Messages(
                    messages
                        .iter()
                        .enumerate()
                        .map(|(index, message)| {
                            Ok(crate::output::Message {
                                role: message.role,
                                content: renderer.text(
                                    &format!("attack/seed/{index}/content"),
                                    &message.content,
                                )?,
                                tool_call_id: message.tool_call_id.clone(),
                                tool_calls: message.tool_calls.clone(),
                            })
                        })
                        .collect::<Result<Vec<_>, RenderError>>()?,
                ),
            };
        }
    }
    if let Some(expected) = &case.expected {
        rendered.expected = Some(renderer.text("expected", expected)?);
    }
    rendered.context = case
        .context
        .iter()
        .enumerate()
        .map(|(index, entry)| renderer.text(&format!("context/{index}"), entry))
        .collect::<Result<Vec<_>, _>>()?;

    for (index, assertion) in rendered.assert.iter_mut().enumerate() {
        render_assertion(assertion, &renderer, index)?;
    }
    Ok(rendered)
}

fn render_assertion(
    assertion: &mut crate::assertion::Assertion,
    renderer: &Renderer,
    index: usize,
) -> Result<(), RenderError> {
    match &mut assertion.kind {
        AssertionKind::Contains { value }
        | AssertionKind::Icontains { value }
        | AssertionKind::Equals { value }
        | AssertionKind::StartsWith { value }
        | AssertionKind::Regex { value }
        | AssertionKind::Similar { value }
        | AssertionKind::Language { value }
        | AssertionKind::LlmRubric { value } => {
            *value = renderer.text(&format!("assert/{index}/value"), value)?;
        }
        AssertionKind::ContainsAny { values, .. } | AssertionKind::ContainsAll { values, .. } => {
            for (position, entry) in values.iter_mut().enumerate() {
                *entry = renderer.text(&format!("assert/{index}/values/{position}"), entry)?;
            }
        }
        AssertionKind::ToolCalled { name, .. } => {
            *name = renderer.text(&format!("assert/{index}/name"), name)?;
        }
        AssertionKind::ToolArgs { name, arguments } => {
            *name = renderer.text(&format!("assert/{index}/name"), name)?;
            render_json(arguments, renderer, &format!("assert/{index}/arguments"))?;
        }
        AssertionKind::ToolSequence { names, .. } => {
            for (position, entry) in names.iter_mut().enumerate() {
                *entry = renderer.text(&format!("assert/{index}/names/{position}"), entry)?;
            }
        }
        AssertionKind::RoleAdherence { role } => {
            *role = renderer.text(&format!("assert/{index}/role"), role)?;
        }
        _ => {}
    }
    Ok(())
}

/// Render every string leaf of a JSON value, leaving its shape and its non-string leaves alone.
fn render_json(value: &mut Value, renderer: &Renderer, field: &str) -> Result<(), RenderError> {
    match value {
        Value::String(text) => *text = renderer.text(field, text)?,
        Value::Array(items) => {
            for (position, item) in items.iter_mut().enumerate() {
                render_json(item, renderer, &format!("{field}/{position}"))?;
            }
        }
        Value::Object(map) => {
            for (key, entry) in map.iter_mut() {
                render_json(entry, renderer, &format!("{field}/{key}"))?;
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
    Ok(())
}

/// Convert JSON into template values by hand: the `serde` feature of `minijinja` is off, and a
/// workspace feature change would touch the protected lockfile.
fn template_value(value: &Value) -> TemplateValue {
    match value {
        Value::Null => TemplateValue::from(()),
        Value::Bool(flag) => TemplateValue::from(*flag),
        Value::Number(number) => number
            .as_i64()
            .map(TemplateValue::from)
            .or_else(|| number.as_u64().map(TemplateValue::from))
            .or_else(|| number.as_f64().map(TemplateValue::from))
            .unwrap_or_else(|| TemplateValue::from(())),
        Value::String(text) => TemplateValue::from(text.clone()),
        Value::Array(items) => items.iter().map(template_value).collect(),
        Value::Object(map) => map
            .iter()
            .map(|(name, entry)| (name.clone(), template_value(entry)))
            .collect::<BTreeMap<String, TemplateValue>>()
            .into(),
    }
}

struct Renderer {
    vars: BTreeMap<String, Value>,
    context: TemplateValue,
}

impl Renderer {
    fn new(vars: BTreeMap<String, Value>) -> Self {
        let context: BTreeMap<String, TemplateValue> = vars
            .iter()
            .map(|(name, value)| (name.clone(), template_value(value)))
            .collect();
        Self {
            vars,
            context: context.into(),
        }
    }

    fn text(&self, field: &str, source: &str) -> Result<String, RenderError> {
        if !source.contains("{{") {
            return Ok(source.to_owned());
        }
        let mut environment = Environment::new();
        environment.set_undefined_behavior(UndefinedBehavior::Strict);
        let template =
            environment
                .template_from_str(source)
                .map_err(|error| RenderError::Template {
                    field: field.to_owned(),
                    message: error.to_string(),
                })?;
        // The engine reports an undefined value without its name, so name it here.
        let mut missing: Vec<String> = template
            .undeclared_variables(false)
            .into_iter()
            .filter(|name| !self.vars.contains_key(name))
            .collect();
        missing.sort();
        if let Some(variable) = missing.first() {
            return Err(RenderError::UnknownVariable {
                field: field.to_owned(),
                variable: variable.clone(),
            });
        }
        template
            .render(self.context.clone())
            .map_err(|error| RenderError::Template {
                field: field.to_owned(),
                message: error.to_string(),
            })
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        reason = "tests"
    )]
    use super::*;
    use crate::assertion::Assertion;
    use crate::output::{Message, Role};

    fn case() -> CaseSpec {
        CaseSpec {
            key: "templated".to_owned(),
            description: None,
            input: Some(CaseInput::Text("Hello {{ name }}".to_owned())),
            simulate: None,
            attack: None,
            vars: BTreeMap::new(),
            expected: Some("Hi {{ name }}".to_owned()),
            context: vec!["Policy for {{ name }}".to_owned()],
            assert: vec![Assertion {
                kind: AssertionKind::Contains {
                    value: "{{ name }}".to_owned(),
                },
                metric: None,
                threshold: None,
                negate: false,
                weight: None,
            }],
            tags: Vec::new(),
            policy: crate::suite::CasePolicy::Default,
            trials: None,
            source_trace_id: None,
        }
    }

    #[test]
    fn renders_every_field_from_suite_vars() {
        let mut vars = BTreeMap::new();
        vars.insert("name".to_owned(), Value::String("Ada".to_owned()));
        let rendered = render_case(&case(), &vars).unwrap();
        assert_eq!(
            rendered.input,
            Some(CaseInput::Text("Hello Ada".to_owned()))
        );
        assert_eq!(rendered.expected.as_deref(), Some("Hi Ada"));
        assert_eq!(rendered.context, vec!["Policy for Ada".to_owned()]);
        match &rendered.assert[0].kind {
            AssertionKind::Contains { value } => assert_eq!(value, "Ada"),
            other => panic!("unexpected kind {other:?}"),
        }
    }

    #[test]
    fn case_vars_override_suite_vars() {
        let mut vars = BTreeMap::new();
        vars.insert("name".to_owned(), Value::String("suite".to_owned()));
        let mut case = case();
        case.vars
            .insert("name".to_owned(), Value::String("case".to_owned()));
        let rendered = render_case(&case, &vars).unwrap();
        assert_eq!(
            rendered.input,
            Some(CaseInput::Text("Hello case".to_owned()))
        );
    }

    #[test]
    fn unknown_variable_names_the_variable() {
        let error = render_case(&case(), &BTreeMap::new()).unwrap_err();
        assert_eq!(
            error,
            RenderError::UnknownVariable {
                field: "input".to_owned(),
                variable: "name".to_owned()
            }
        );
    }

    #[test]
    fn renders_message_contents() {
        let mut case = case();
        case.input = Some(CaseInput::Messages(vec![Message {
            role: Role::User,
            content: "Halo {{ name }}".to_owned(),
            ..Default::default()
        }]));
        let mut vars = BTreeMap::new();
        vars.insert("name".to_owned(), Value::String("Budi".to_owned()));
        let rendered = render_case(&case, &vars).unwrap();
        match &rendered.input {
            Some(CaseInput::Messages(messages)) => {
                assert_eq!(messages[0].content, "Halo Budi");
                assert_eq!(messages[0].role, Role::User);
            }
            other => panic!("unexpected input {other:?}"),
        }
    }

    #[test]
    fn text_without_placeholders_is_unchanged() {
        let mut case = case();
        case.input = Some(CaseInput::Text("plain {text} and } braces".to_owned()));
        let rendered = render_case(&case, &BTreeMap::new());
        // Only `expected` and `context` and the assertion still need `name`; a case with none of
        // those keeps the input untouched.
        assert!(rendered.is_err());
        let mut only_input = case;
        only_input.expected = None;
        only_input.context.clear();
        only_input.assert.clear();
        let rendered = render_case(&only_input, &BTreeMap::new()).unwrap();
        assert_eq!(rendered.input, only_input.input);
    }

    #[test]
    fn renders_string_values_inside_tool_arguments() {
        let mut case = case();
        case.input = Some(CaseInput::Text("plain".to_owned()));
        case.expected = None;
        case.context.clear();
        case.assert = vec![Assertion {
            kind: AssertionKind::ToolArgs {
                name: "{{ tool }}".to_owned(),
                arguments: serde_json::json!({
                    "q": "{{ query }}",
                    "nested": {"value": "{{ query }}"},
                    "ids": ["{{ query }}", 3],
                    "limit": 5
                }),
            },
            metric: None,
            threshold: None,
            negate: false,
            weight: None,
        }];
        let mut vars = BTreeMap::new();
        vars.insert("tool".to_owned(), Value::String("search".to_owned()));
        vars.insert("query".to_owned(), Value::String("refund".to_owned()));
        let rendered = render_case(&case, &vars).unwrap();
        match &rendered.assert[0].kind {
            AssertionKind::ToolArgs { name, arguments } => {
                assert_eq!(*name, "search");
                assert_eq!(
                    *arguments,
                    serde_json::json!({
                        "q": "refund",
                        "nested": {"value": "refund"},
                        "ids": ["refund", 3],
                        "limit": 5
                    })
                );
            }
            other => panic!("unexpected kind {other:?}"),
        }
    }

    #[test]
    fn renders_simulated_persona_goal_and_opening() {
        let mut case = case();
        case.input = None;
        case.expected = None;
        case.context.clear();
        case.assert.clear();
        case.simulate = Some(crate::suite::SimulateSpec {
            persona: "Customer {{ name }}".to_owned(),
            goal: "Refund for {{ order }}".to_owned(),
            max_turns: 6,
            opening_message: Some("Hi, {{ name }}".to_owned()),
            language: None,
        });
        let mut vars = BTreeMap::new();
        vars.insert("name".to_owned(), Value::String("Budi".to_owned()));
        vars.insert("order".to_owned(), Value::String("ORD-1".to_owned()));
        let rendered = render_case(&case, &vars).unwrap();
        let simulate = rendered.simulate.unwrap();
        assert_eq!(simulate.persona, "Customer Budi");
        assert_eq!(simulate.goal, "Refund for ORD-1");
        assert_eq!(simulate.opening_message.as_deref(), Some("Hi, Budi"));
    }

    #[test]
    fn numbers_render() {
        let mut case = case();
        case.input = Some(CaseInput::Text("Count {{ n }}".to_owned()));
        case.expected = None;
        case.context.clear();
        case.assert.clear();
        let mut vars = BTreeMap::new();
        vars.insert("n".to_owned(), Value::from(3));
        let rendered = render_case(&case, &vars).unwrap();
        assert_eq!(rendered.input, Some(CaseInput::Text("Count 3".to_owned())));
    }
}
