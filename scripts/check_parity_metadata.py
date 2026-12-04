#!/usr/bin/env python3

import argparse
import json
import re
import sys
from pathlib import Path

try:
    import check_wikijump_feature_contracts as feature_contracts
    import check_wikijump_full_pages as full_pages
    import check_wikijump_runtime_contracts as runtime_contracts
    import wikidot_parity as parity
except ImportError:
    from scripts import check_wikijump_feature_contracts as feature_contracts
    from scripts import check_wikijump_full_pages as full_pages
    from scripts import check_wikijump_runtime_contracts as runtime_contracts
    from scripts import wikidot_parity as parity

ROOT = Path(__file__).resolve().parents[1]
PARITY_DIR = ROOT / "tests/fixtures/wikidot-parity"
BINDINGS = PARITY_DIR / "bindings.json"
FEATURE_CONTRACTS = PARITY_DIR / "wikijump-feature-contracts.json"
RUNTIME_CONTRACTS = PARITY_DIR / "caller-runtime-contracts.json"
NORMALIZATION_CONTRACTS = PARITY_DIR / "comparison-normalization-contracts.json"
DOWNSTREAM_PAGES = PARITY_DIR / "downstream-pages.json"
LEGACY_REFERENCES = PARITY_DIR / "legacy-acquisition-references.json"
TEST_CORPUS_ATTRIBUTION = ROOT / "LICENSES/ATTRIBUTION-test-corpus.json"

FEATURE_SCHEMA = "ftml.wikijump_feature_contracts.v2"
RUNTIME_SCHEMA = "ftml.wikidot_parity.caller_runtime_contracts.v1"
NORMALIZATION_SCHEMA = "ftml.wikidot_parity.comparison_normalization_contracts.v1"
DOWNSTREAM_SCHEMA = "ftml.wikijump_downstream_pages.v1"
LEGACY_REFERENCES_SCHEMA = "ftml.wikidot_parity.legacy_acquisition_references.v1"
ATTRIBUTION_SCHEMA = "ftml.test-corpus-attribution.v1"

PROPERTY_AXES = {f"P{index}" for index in range(1, 9)}
PROPERTY_OWNERS = {"ftml", "wikijump", "shared", "not-applicable"}
DIFFERENCE_CLASSES = {"browser-rendering-whitespace", "page-preview-root-whitespace"}
REDUCTIONS = {"reduced-page-fragments", "structural-syntax-only", "synthetic-syntax-only", "minimal-syntax-only"}
EXPECTED_OUTPUTS = {
    "live-wikidot-rendering",
    "saved-page-rendering",
    "reference-rendering",
    "saved-page-rendering-with-php-corroboration",
    "measured-behavior-applied-to-reduction",
}
ENTRY_KEYS = {"id", "cases", "prefixes", "evidence", "reduction", "expected_output", "qualification"}
EVIDENCE_KEYS = {
    "kind",
    "sites",
    "probes",
    "records",
    "findings",
    "reference_snapshot",
    "reference_commit",
    "capture_sha256",
    "source_sha256",
    "html_sha256",
    "captured_on",
    "nodes",
    "communities",
}
PROVENANCE_KEYS = {"sites", "probes", "records", "findings", "reference_snapshot", "capture_sha256", "source_sha256", "communities"}
KEBAB = re.compile(r"^[a-z0-9]+(?:-[a-z0-9]+)*$")
RECORD_TOKEN = re.compile(r"^[0-9a-z][0-9a-z-]{1,63}$")
HEX_40 = re.compile(r"^[0-9a-f]{40}$")
HEX_64 = re.compile(r"^[0-9a-f]{64}$")
DATE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
CROSS_REPO_EXACT = {
    "scripts/check_parity_metadata.py",
    "scripts/check_parity_metadata_test.py",
    "scripts/check_wikijump_feature_contracts.py",
    "scripts/check_wikijump_runtime_contracts.py",
    "scripts/check_wikijump_full_pages.py",
}


def load_json(path):
    return json.loads(Path(path).read_text(encoding="utf-8"))


def schema_document(path, schema, key):
    document = load_json(path)
    if not isinstance(document, dict) or document.get("schema") != schema or set(document) != {"schema", key} or not isinstance(document.get(key), list):
        raise ValueError(f"{path}: invalid schema document")
    return document[key]


def string_list(value):
    return isinstance(value, list) and bool(value) and all(isinstance(item, str) and item for item in value)


def legacy_allowance(root, cases):
    path = root / LEGACY_REFERENCES.relative_to(ROOT)
    try:
        rows = schema_document(path, LEGACY_REFERENCES_SCHEMA, "references")
    except ValueError as error:
        return set(), [str(error)]
    errors = []
    allowance = set()
    for row in rows:
        case_id = row.get("case_id", "<missing>") if isinstance(row, dict) else "<invalid>"
        if not isinstance(row, dict) or set(row) != {"artifact", "case_id"}:
            errors.append(f"{case_id}: invalid legacy acquisition row")
            continue
        artifact = row["artifact"]
        if not isinstance(artifact, str) or not re.fullmatch(r"tests/fixtures/wikidot-parity/references-[^/]+\.jsonl", artifact):
            errors.append(f"{case_id}: invalid legacy acquisition artifact")
        if case_id not in cases:
            errors.append(f"{case_id}: unknown corpus case")
        key = (artifact, case_id)
        if key in allowance:
            errors.append(f"{case_id}: duplicate legacy acquisition row")
        allowance.add(key)
    return allowance, errors


def current_references(root, cases, allowance):
    current = {}
    errors = []
    used_allowance = set()
    artifact_dir = root / "tests/fixtures/wikidot-parity"
    for path in sorted(artifact_dir.glob("references-*.jsonl")):
        artifact = path.relative_to(root).as_posix()
        try:
            references = parity.records(path)
        except ValueError as error:
            errors.append(str(error))
            continue
        for reference in references:
            syntax_case = reference.get("syntax_case") if isinstance(reference, dict) else {}
            case_id = syntax_case.get("case_id") if isinstance(syntax_case, dict) else None
            case = cases.get(case_id)
            if case is None:
                errors.append(f"{path}: reference has unknown case {case_id}")
                continue
            key = (artifact, case_id)
            try:
                parity.validate_reference_shape(reference, case, allow_unrecorded_tool_identity=key in allowance)
            except ValueError as error:
                errors.append(f"{path}: {error}")
                continue
            provenance = reference.get("provenance", {})
            if not {"wikidot_py_version", "wikidot_py_commit", "requirements_sha256"} & set(provenance):
                used_allowance.add(key)
            if syntax_case["source"] != case["source"]:
                continue
            if syntax_case != parity.projected_case(case):
                errors.append(f"{path}: invalid current reference for {case_id}")
                continue
            previous = current.get(case_id)
            if previous is None or reference.get("captured_at", "") > previous.get("captured_at", ""):
                current[case_id] = dict(reference, case_id=case_id)
    for artifact, case_id in sorted(allowance - used_allowance):
        errors.append(f"{artifact}: legacy acquisition row is stale or unneeded for {case_id}")
    return current, errors


def validate_feature_contracts(document, cases):
    errors = []
    seen_ids = set()
    seen_features = set()
    for contract in document:
        cid = contract.get("id", "<missing>") if isinstance(contract, dict) else "<invalid>"
        if not isinstance(contract, dict) or set(contract) != {"id", "wikijump_feature_id", "cases", "property_owners"}:
            errors.append(f"{cid}: invalid feature contract shape")
            continue
        if not isinstance(contract["id"], str) or not KEBAB.fullmatch(contract["id"]):
            errors.append(f"{cid}: invalid id")
        if contract["id"] in seen_ids:
            errors.append(f"{cid}: duplicate id")
        seen_ids.add(contract["id"])
        feature = contract["wikijump_feature_id"]
        if not isinstance(feature, str) or not feature.startswith("syntax-"):
            errors.append(f"{cid}: invalid Wikijump feature id")
        if feature in seen_features:
            errors.append(f"{cid}: duplicate Wikijump feature id")
        seen_features.add(feature)
        if not string_list(contract["cases"]):
            errors.append(f"{cid}: cases must be a non-empty string array")
        else:
            for case_id in contract["cases"]:
                if case_id not in cases:
                    errors.append(f"{cid}: unknown corpus case {case_id}")
        owners = contract["property_owners"]
        if not isinstance(owners, dict) or set(owners) != PROPERTY_AXES or any(owner not in PROPERTY_OWNERS for owner in owners.values()):
            errors.append(f"{cid}: property owners must cover P1-P8 with ftml/wikijump/shared/not-applicable")
    return errors


def validate_runtime_contracts(document, cases, bindings):
    errors = []
    seen = set()
    for contract in document:
        cid = contract.get("id", "<missing>") if isinstance(contract, dict) else "<invalid>"
        if not isinstance(contract, dict) or set(contract) != {"id", "wikijump_test", "cases"}:
            errors.append(f"{cid}: invalid caller-runtime contract shape")
            continue
        if not isinstance(contract["id"], str) or not KEBAB.fullmatch(contract["id"]):
            errors.append(f"{cid}: invalid id")
        if contract["id"] in seen:
            errors.append(f"{cid}: duplicate id")
        seen.add(contract["id"])
        if not isinstance(contract["wikijump_test"], str) or "::" not in contract["wikijump_test"]:
            errors.append(f"{cid}: invalid Wikijump test id")
        if not string_list(contract["cases"]):
            errors.append(f"{cid}: cases must be a non-empty string array")
            continue
        for case_id in contract["cases"]:
            if case_id not in cases:
                errors.append(f"{cid}: unknown corpus case {case_id}")
            elif bindings.get(case_id, {}).get("disposition") != "caller-runtime":
                errors.append(f"{cid}: {case_id} is not bound as caller-runtime")
    return errors


def validate_normalization_contracts(document, cases, bindings, feature_ids):
    errors = []
    seen = set()
    for contract in document:
        case_id = contract.get("case_id", "<missing>") if isinstance(contract, dict) else "<invalid>"
        if not isinstance(contract, dict) or set(contract) != {"case_id", "difference_class", "wikijump_feature_id", "review"}:
            errors.append(f"{case_id}: invalid comparison-normalization contract shape")
            continue
        if case_id in seen:
            errors.append(f"{case_id}: duplicate case id")
        seen.add(case_id)
        if case_id not in cases:
            errors.append(f"{case_id}: unknown corpus case")
        if contract["difference_class"] not in DIFFERENCE_CLASSES:
            errors.append(f"{case_id}: invalid difference class")
        if contract["wikijump_feature_id"] not in feature_ids:
            errors.append(f"{case_id}: feature id has no feature contract")
        if not isinstance(contract["review"], str) or not contract["review"].strip():
            errors.append(f"{case_id}: review must be substantive")
        if bindings.get(case_id, {}).get("disposition") != "comparison-normalization":
            errors.append(f"{case_id}: binding is not comparison-normalization")
    return errors


def validate_downstream_pages(document):
    errors = []
    seen_ids = set()
    seen_paths = set()
    for page in document:
        page_id = page.get("id", "<missing>") if isinstance(page, dict) else "<invalid>"
        if not isinstance(page, dict) or set(page) != {"id", "path", "sha256", "site", "page", "title"}:
            errors.append(f"{page_id}: invalid downstream page shape")
            continue
        if not isinstance(page["id"], str) or not KEBAB.fullmatch(page["id"]):
            errors.append(f"{page_id}: invalid id")
        if page["id"] in seen_ids:
            errors.append(f"{page_id}: duplicate id")
        seen_ids.add(page["id"])
        if not isinstance(page["path"], str) or not page["path"].startswith("deepwell/seeder/"):
            errors.append(f"{page_id}: invalid downstream path")
        if page["path"] in seen_paths:
            errors.append(f"{page_id}: duplicate path")
        seen_paths.add(page["path"])
        if not isinstance(page["sha256"], str) or not HEX_64.fullmatch(page["sha256"]):
            errors.append(f"{page_id}: invalid source hash")
        for field in ("site", "page", "title"):
            if not isinstance(page[field], str) or not page[field]:
                errors.append(f"{page_id}: invalid {field}")
    return errors


def validate_string_field(errors, evidence, field, pattern=None):
    value = evidence.get(field)
    if value is not None and (not isinstance(value, str) or not value or (pattern is not None and not pattern.fullmatch(value))):
        errors.append(f"attribution evidence field {field} is invalid")


def validate_attribution(document, cases, root):
    errors = []
    license_info = document.get("license") if isinstance(document, dict) else None
    community_urls = license_info.get("community_urls") if isinstance(license_info, dict) else None
    if (not isinstance(license_info, dict) or
            set(license_info) != {"spdx", "text", "url", "communities", "community_urls"} or
            license_info.get("spdx") != "CC-BY-SA-3.0" or
            license_info.get("text") != "LICENSES/CC-BY-SA-3.0.txt" or
            license_info.get("url") != "https://creativecommons.org/licenses/by-sa/3.0/" or
            license_info.get("communities") != ["scp-wiki", "scp-jp"] or
            community_urls != {
                "scp-wiki": "https://scp-wiki.wikidot.com/",
                "scp-jp": "https://scp-jp.wikidot.com/",
            }):
        errors.append("attribution license owner is invalid")
    elif not (root / license_info["text"]).is_file():
        errors.append("attribution license text is missing")

    entries = document.get("entries") if isinstance(document, dict) else None
    if not isinstance(entries, list) or not entries:
        return errors + ["attribution entries must be a non-empty array"]

    seen_ids = set()
    covered = {}
    for entry in entries:
        entry_id = entry.get("id", "<missing>") if isinstance(entry, dict) else "<invalid>"
        if not isinstance(entry, dict) or not set(entry) <= ENTRY_KEYS or not {"id", "evidence", "reduction", "expected_output"} <= set(entry):
            errors.append(f"{entry_id}: invalid attribution entry shape")
            continue
        if not isinstance(entry_id, str) or not KEBAB.fullmatch(entry_id):
            errors.append(f"{entry_id}: invalid id")
        if entry_id in seen_ids:
            errors.append(f"{entry_id}: duplicate id")
        seen_ids.add(entry_id)
        if "cases" in entry and not isinstance(entry["cases"], list):
            errors.append(f"{entry_id}: cases must be an array")
        if "prefixes" in entry and not string_list(entry["prefixes"]):
            errors.append(f"{entry_id}: prefixes must be a non-empty string array")
        if "cases" not in entry and "prefixes" not in entry:
            errors.append(f"{entry_id}: entry covers no cases")

        entry_cases = set()
        for case_id in entry.get("cases", []) if isinstance(entry.get("cases"), list) else []:
            if case_id not in cases:
                errors.append(f"{entry_id}: unknown corpus case {case_id}")
            entry_cases.add(case_id)
        for prefix in entry.get("prefixes", []) if isinstance(entry.get("prefixes"), list) else []:
            matches = {case_id for case_id in cases if case_id.startswith(prefix)}
            if not matches:
                errors.append(f"{entry_id}: prefix {prefix} covers no corpus cases")
            entry_cases.update(matches)
        for case_id in entry_cases:
            if case_id in covered:
                errors.append(f"{entry_id}: {case_id} is already covered by {covered[case_id]}")
            covered.setdefault(case_id, entry_id)

        if entry.get("reduction") not in REDUCTIONS:
            errors.append(f"{entry_id}: invalid reduction")
        if entry.get("expected_output") not in EXPECTED_OUTPUTS:
            errors.append(f"{entry_id}: invalid expected output")
        evidence = entry.get("evidence")
        if not isinstance(evidence, dict) or not set(evidence) <= EVIDENCE_KEYS or not set(evidence) & PROVENANCE_KEYS:
            errors.append(f"{entry_id}: invalid or unprovenanced evidence")
            continue
        validate_string_field(errors, evidence, "kind", KEBAB)
        validate_string_field(errors, evidence, "reference_snapshot")
        validate_string_field(errors, evidence, "reference_commit", HEX_40)
        for field in ("source_sha256", "html_sha256"):
            value = evidence.get(field)
            values = value if isinstance(value, list) else [value]
            if value is not None and (not values or any(not isinstance(item, str) or not HEX_64.fullmatch(item) for item in values)):
                errors.append(f"attribution evidence field {field} is invalid")
        validate_string_field(errors, evidence, "captured_on", DATE)
        for field in ("sites", "probes", "communities"):
            if field in evidence and not string_list(evidence[field]):
                errors.append(f"{entry_id}: evidence {field} must be a non-empty string array")
        for field in ("records", "capture_sha256"):
            if field in evidence:
                values = evidence[field]
                pattern = HEX_64 if field == "capture_sha256" else RECORD_TOKEN
                if not isinstance(values, list) or not values or any(not isinstance(value, str) or not pattern.fullmatch(value) for value in values):
                    errors.append(f"{entry_id}: evidence {field} has invalid hashes")
        for field in ("findings", "nodes"):
            if field in evidence and (not isinstance(evidence[field], list) or not evidence[field] or any(not isinstance(value, int) or value <= 0 for value in evidence[field])):
                errors.append(f"{entry_id}: evidence {field} must be positive integers")

    harvest_cases = {case_id for case_id in cases if case_id.startswith("test--harvest-")}
    missing_harvest = harvest_cases - covered.keys()
    for case_id in sorted(missing_harvest):
        errors.append(f"harvest case lacks attribution coverage: {case_id}")
    return errors


def validate_schema_documents(root, cases, bindings):
    errors = []
    try:
        feature_document = schema_document(root / FEATURE_CONTRACTS.relative_to(ROOT), FEATURE_SCHEMA, "contracts")
    except ValueError as error:
        errors.append(str(error))
        feature_document = []
    try:
        runtime_document = schema_document(root / RUNTIME_CONTRACTS.relative_to(ROOT), RUNTIME_SCHEMA, "contracts")
    except ValueError as error:
        errors.append(str(error))
        runtime_document = []
    try:
        normalization_document = schema_document(root / NORMALIZATION_CONTRACTS.relative_to(ROOT), NORMALIZATION_SCHEMA, "contracts")
    except ValueError as error:
        errors.append(str(error))
        normalization_document = []
    try:
        downstream_document = schema_document(root / DOWNSTREAM_PAGES.relative_to(ROOT), DOWNSTREAM_SCHEMA, "pages")
    except ValueError as error:
        errors.append(str(error))
        downstream_document = []
    try:
        attribution_document = load_json(root / TEST_CORPUS_ATTRIBUTION.relative_to(ROOT))
        if attribution_document.get("schema") != ATTRIBUTION_SCHEMA or set(attribution_document) != {"schema", "license", "entries"}:
            raise ValueError(f"{TEST_CORPUS_ATTRIBUTION}: invalid schema document")
    except (ValueError, KeyError, AttributeError) as error:
        errors.append(str(error))
        attribution_document = {"license": {}, "entries": []}

    errors.extend(validate_feature_contracts(feature_document, cases))
    errors.extend(validate_runtime_contracts(runtime_document, cases, bindings))
    feature_ids = {contract.get("wikijump_feature_id") for contract in feature_document if isinstance(contract, dict)}
    errors.extend(validate_normalization_contracts(normalization_document, cases, bindings, feature_ids))
    errors.extend(validate_downstream_pages(downstream_document))
    errors.extend(validate_attribution(attribution_document, cases, root))
    return errors


def needs_wikijump(paths):
    return any(
        path in CROSS_REPO_EXACT or path.startswith("tests/fixtures/wikidot-parity/")
        for path in paths
    )


def check_repository(root=ROOT, wikijump_root=None):
    root = Path(root)
    errors = []
    try:
        cases = parity.load_cases(root)
    except ValueError as error:
        return [str(error)]

    allowance, allowance_errors = legacy_allowance(root, cases)
    errors.extend(allowance_errors)
    references, reference_errors = current_references(root, cases, allowance)
    errors.extend(reference_errors)
    try:
        bindings = parity.load_bindings(root / BINDINGS.relative_to(ROOT), cases, references)
        if set(bindings) != set(references):
            errors.append("bindings do not cover the same current references")
    except ValueError as error:
        errors.append(str(error))
        bindings = {}

    errors.extend(validate_schema_documents(root, cases, bindings))

    if wikijump_root is not None:
        wikijump_root = Path(wikijump_root).resolve()
        errors.extend(feature_contracts.check(wikijump_root, root / FEATURE_CONTRACTS.relative_to(ROOT)))
        errors.extend(runtime_contracts.check_contracts(wikijump_root, root / RUNTIME_CONTRACTS.relative_to(ROOT)))
        try:
            full_pages.load_cases(wikijump_root, root / DOWNSTREAM_PAGES.relative_to(ROOT))
        except ValueError as error:
            errors.append(str(error))
    return errors


def main(argv=None):
    parser = argparse.ArgumentParser(description="Validate schema-owned FTML Wikidot parity metadata.")
    parser.add_argument("--wikijump-root", type=Path)
    parser.add_argument("--paths-file", type=Path)
    parser.add_argument("--print-wikijump-needed", action="store_true")
    args = parser.parse_args(argv)

    if args.print_wikijump_needed:
        paths = args.paths_file.read_text(encoding="utf-8").splitlines() if args.paths_file else []
        print("true" if needs_wikijump(paths) else "false")
        return 0

    errors = check_repository(ROOT, args.wikijump_root)
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print(json.dumps({"status": "pass", "cross_repository": args.wikijump_root is not None}, sort_keys=True))
    return 0


if __name__ == "__main__":
    sys.exit(main())
