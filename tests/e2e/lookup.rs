use std::collections::HashMap;

use serde_json::Value;

use crate::operations::{LiveOperation, placeholders};
use crate::support::Run;
use crate::test_bed::Scenario;

#[derive(Clone, Copy)]
struct Source<'a> {
    list: &'a str,
    filter: Option<&'static str>,
    pointer: &'static str,
}

struct PathSource {
    under: &'static str,
    placeholder: &'static str,
    source: Source<'static>,
}

struct QuerySource {
    read: &'static str,
    option: &'static str,
    source: Source<'static>,
}

pub const FILED_DOCUMENT: &str = "E2E Read sweep Document";
const IS_FILED_DOCUMENT: &str = "title eq 'E2E Read sweep Document'";

const PATH_SOURCES: [PathSource; 8] = [
    PathSource {
        under: "/api/v1/check-runs/{id}",
        placeholder: "id",
        source: Source {
            list: "/api/v1/check-results",
            filter: None,
            pointer: "/checkRunId",
        },
    },
    PathSource {
        under: "/api/v1/frameworks/{frameworkId}/requirements/{code}",
        placeholder: "code",
        source: Source {
            list: "/api/v1/frameworks/{frameworkId}/requirements",
            filter: None,
            pointer: "/code",
        },
    },
    PathSource {
        under: "/api/v1/conversations/{id}",
        placeholder: "id",
        source: Source {
            list: "/api/v1/conversations",
            filter: None,
            pointer: "/id",
        },
    },
    PathSource {
        under: "/api/v1/attachments/{id}/file",
        placeholder: "id",
        source: Source {
            list: "/api/v1/attachments",
            filter: Some("originalFilename ne null"),
            pointer: "/id",
        },
    },
    PathSource {
        under: "/api/v1/course-library/{slug}",
        placeholder: "slug",
        source: Source {
            list: "/api/v1/course-library",
            filter: None,
            pointer: "/slug",
        },
    },
    PathSource {
        under: "/api/v1/documents/{id}/files/{attachmentId}",
        placeholder: "id",
        source: Source {
            list: "/api/v1/documents",
            filter: Some(IS_FILED_DOCUMENT),
            pointer: "/id",
        },
    },
    PathSource {
        under: "/api/v1/documents/{id}/files/{attachmentId}",
        placeholder: "attachmentId",
        source: Source {
            list: "/api/v1/documents/{id}",
            filter: None,
            pointer: "/currentFile/attachmentId",
        },
    },
    PathSource {
        under: "/api/v1/frameworks/{frameworkId}/statement/issues/{issueNumber}",
        placeholder: "issueNumber",
        source: Source {
            list: "/api/v1/frameworks/{frameworkId}/statement/issues",
            filter: None,
            pointer: "/issueNumber",
        },
    },
];

const QUERY_SOURCES: [QuerySource; 1] = [QuerySource {
    read: "/api/v1/invitations/preview",
    option: "--person-ids",
    source: Source {
        list: "/api/v1/people",
        filter: None,
        pointer: "/id",
    },
}];

pub fn read_at<'a>(operations: &'a [LiveOperation], path: &str) -> Option<&'a LiveOperation> {
    operations.iter().find(|operation| {
        operation.is_read() && operation.path == path && operation.command.is_some()
    })
}

pub enum Verdict {
    Passed,
    Skipped(String),
    Failed(String),
}

pub struct Lookup<'a> {
    pub operations: &'a [LiveOperation],
    scenario: &'a Scenario,
    runs: HashMap<Vec<String>, Run>,
}

impl<'a> Lookup<'a> {
    pub fn new(scenario: &'a Scenario, operations: &'a [LiveOperation]) -> Self {
        Lookup {
            operations,
            scenario,
            runs: HashMap::new(),
        }
    }

    pub fn run(&mut self, args: Vec<String>) -> &Run {
        let scenario = self.scenario;
        self.runs.entry(args).or_insert_with_key(|args| {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            scenario.run(&args)
        })
    }

    pub fn path_values(&mut self, path: &str) -> Result<Vec<String>, Verdict> {
        let mut known: Vec<(&str, String)> = Vec::new();
        for name in placeholders(path) {
            let placeholder = format!("{{{name}}}");
            let Some((before, _)) = path.split_once(&placeholder) else {
                continue;
            };
            let source = PATH_SOURCES
                .iter()
                .find(|entry| path.starts_with(entry.under) && entry.placeholder == name)
                .map_or(
                    Source {
                        list: before.trim_end_matches('/'),
                        filter: None,
                        pointer: "/id",
                    },
                    |entry| entry.source,
                );
            let value = self.first_value(source, &known)?;
            known.push((name, value));
        }
        Ok(known.into_iter().map(|(_, value)| value).collect())
    }

    pub fn query_args(&mut self, path: &str) -> Result<Vec<String>, Verdict> {
        let Some(query) = QUERY_SOURCES.iter().find(|query| query.read == path) else {
            return Ok(Vec::new());
        };
        let value = self.first_value(query.source, &[])?;
        Ok(vec![query.option.to_string(), value])
    }

    fn first_value(&mut self, source: Source, known: &[(&str, String)]) -> Result<String, Verdict> {
        let Source {
            list,
            filter,
            pointer,
        } = source;
        let operations = self.operations;
        let Some(command) = read_at(operations, list).and_then(|read| read.command.as_ref()) else {
            return Err(Verdict::Failed(format!(
                "no read at `{list}` to take `{pointer}` from"
            )));
        };
        let mut args = command.args();
        for name in placeholders(list) {
            let Some((_, value)) = known.iter().find(|(known, _)| *known == name) else {
                return Err(Verdict::Failed(format!(
                    "no value for `{{{name}}}` in `{list}`"
                )));
            };
            args.push(value.clone());
        }
        if let Some(filter) = filter {
            args.extend(["--filter".to_string(), filter.to_string()]);
        }

        let shown = format!("compliance {}", args.join(" "));
        let run = self.run(args);
        let printed = match serde_json::from_str::<Value>(&run.stdout) {
            Ok(printed) if run.code == 0 => printed,
            _ => {
                return Err(Verdict::Failed(format!(
                    "the read `{shown}` it takes `{pointer}` from failed with exit {}",
                    run.code
                )));
            }
        };
        let first = match printed["items"].as_array().or(printed.as_array()) {
            Some(items) => items
                .first()
                .ok_or_else(|| Verdict::Skipped(format!("the list `{shown}` is empty")))?,
            None => &printed,
        };
        match first.pointer(pointer) {
            Some(Value::String(text)) if !text.is_empty() => Ok(text.clone()),
            Some(Value::Number(number)) => Ok(number.to_string()),
            _ => Err(Verdict::Failed(format!(
                "`{shown}` gives no `{pointer}` in its first item"
            ))),
        }
    }
}
