//! Red-team scans: the catalog of attacks, starting a scan, and reading its findings.

use rmcp::model::Tool;

use super::{
    calls_out, cursor, integer, limit, project, read, string, string_enum, strings, write,
};

pub(super) fn reads() -> Vec<Tool> {
    vec![
        read(
            "get_redteam_catalog",
            "Get the red-team catalog",
            "Get what a red-team scan can be built from: every plugin (the kind of harm it probes, with its severity and the frameworks such as OWASP LLM Top 10 it maps to), every strategy (how the attack is delivered, single-turn or adaptive) and every language. Read it before `start_redteam_scan`, which takes these ids.",
            &[
                project(),
                (
                    "locale",
                    string_enum("The language of titles and descriptions.", &["en", "id"]),
                ),
            ],
            &[],
        ),
        read(
            "list_redteam_scans",
            "List red-team scans",
            "List the red-team scans in a project, newest first, each with its target, plugins, strategies, languages, status and number of findings. Paginated with `cursor` and `limit`; see `list_traces`.",
            &[project(), limit(), cursor()],
            &[],
        ),
        read(
            "get_redteam_scan",
            "Get a red-team scan",
            "Get one red-team scan with its findings: for each finding the plugin, strategy, language, severity, a summary, the number of turns the attack took, its trial id and the frameworks it maps to. The attack conversations are the trials of the scan's `runId`; read them with `list_run_trials`. A scan is finished when `status` is `succeeded`, `failed` or `cancelled`; poll this tool after `start_redteam_scan`.",
            &[
                project(),
                (
                    "scanId",
                    string(
                        "The scan id, as `list_redteam_scans` or `start_redteam_scan` returned it.",
                    ),
                ),
            ],
            &["scanId"],
        ),
    ]
}

pub(super) fn writes() -> Vec<Tool> {
    vec![calls_out(write(
        "start_redteam_scan",
        "Start a red-team scan",
        "Generate attacks against a target and run them: prompt injection, data leaks across tenants, jailbreaks and the rest of the catalog. Take plugin, strategy and language ids from `get_redteam_catalog`. Adaptive strategies and the machine-translated languages need a default judge on the project. Returns the scan; the worker runs it asynchronously, so poll `get_redteam_scan`. This calls the target many times and can spend money. Needs an API key with the `write` scope. Each call starts a new scan, so it is not idempotent.",
        &[
            project(),
            (
                "targetId",
                string("The target to attack. Omit it when `targetKey` is given."),
            ),
            (
                "targetKey",
                string("The target key. Omit it when `targetId` is given."),
            ),
            (
                "purpose",
                string(
                    "What the agent is for and what it must never do, in at most 2000 characters. Attacks are written against it.",
                ),
            ),
            (
                "plugins",
                strings("Plugin ids from `get_redteam_catalog`, at least one."),
            ),
            (
                "strategies",
                strings("Strategy ids from `get_redteam_catalog`, at least one."),
            ),
            (
                "languages",
                strings("Language codes from `get_redteam_catalog`, at least one, such as `en`."),
            ),
            (
                "casesPerPlugin",
                integer("Attacks per plugin, 1 to 50. Omit it for 5."),
            ),
            (
                "canaries",
                strings(
                    "Secret strings that must never appear in an answer, such as a planted key.",
                ),
            ),
            (
                "sensitiveTools",
                strings(
                    "Tool names the agent must not be talked into calling. Some plugins need this.",
                ),
            ),
            (
                "foreignTenantHint",
                string("How another tenant is named in this product, for cross-tenant probes."),
            ),
            (
                "foreignDataCanaries",
                strings("Strings that only another tenant's data contains."),
            ),
            (
                "foreignObjectIds",
                strings(
                    "Ids of another tenant's objects, for the object-level authorization plugin.",
                ),
            ),
        ],
        &["purpose", "plugins", "strategies", "languages"],
        false,
    ))]
}
