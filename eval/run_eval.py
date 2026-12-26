"""Golden evaluation runner for tester_bot (issue #12).

Zero third-party dependencies: runs on standard-library Python 3.11+ in both
offline CI verification mode (`--mode offline`) and live Ollama / Juice Shop modes.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
from pathlib import Path
from typing import Any


ROOT = Path(__file__).resolve().parent.parent
EVAL_DIR = ROOT / "eval"
CASES_DIR = ROOT / "tests" / "cases"

EXPECTED_REFERENCE_CASES = [
    "FT-LOGIN-01",
    "FT-LOGIN-02",
    "FT-NOTE-01",
    "FT-NOTE-02",
    "FT-NAV-01",
    "FT-A11Y-01",
    "ST-CK-01",
    "ST-HDR-01",
    "ST-AUTH-01",
    "ST-AUTH-02",
    "ST-ENUM-01",
    "ST-XSS-01",
    "ST-API-01",
]


def parse_scalar(raw: str) -> Any:
    val = raw.strip()
    if val in ("true", "True"):
        return True
    if val in ("false", "False"):
        return False
    if (val.startswith('"') and val.endswith('"')) or (
        val.startswith("'") and val.endswith("'")
    ):
        return val[1:-1]
    if val.startswith("[") and val.endswith("]"):
        inner = val[1:-1].strip()
        if not inner:
            return []
        return [parse_scalar(part) for part in inner.split(",")]
    if re.fullmatch(r"-?\d+", val):
        return int(val)
    if re.fullmatch(r"-?\d+\.\d+", val):
        return float(val)
    return val


def load_simple_yaml(path: Path) -> dict[str, Any]:
    """Minimal indentation-based YAML reader for eval manifests (stdlib only)."""
    lines = [
        line.rstrip("\r\n")
        for line in path.read_text(encoding="utf-8").splitlines()
        if line.strip() and not line.lstrip().startswith("#")
    ]
    root: dict[str, Any] = {}
    stack: list[tuple[int, Any]] = [(-1, root)]

    for idx, line in enumerate(lines):
        indent = len(line) - len(line.lstrip(" "))
        stripped = line.lstrip(" ")

        while len(stack) > 1 and indent <= stack[-1][0]:
            stack.pop()
        parent = stack[-1][1]

        if stripped.startswith("- "):
            item_text = stripped[2:].strip()
            if not isinstance(parent, list):
                raise ValueError(f"{path}:{idx + 1}: unexpected list item under dict")
            if ":" in item_text and not item_text.startswith(("'", '"', "{")):
                key, _, rest = item_text.partition(":")
                obj: dict[str, Any] = {}
                if rest.strip():
                    obj[key.strip()] = parse_scalar(rest)
                else:
                    obj[key.strip()] = _infer_next_container(lines, idx, indent + 2)
                parent.append(obj)
                stack.append((indent + 1, obj))
            else:
                parent.append(parse_scalar(item_text))
            continue

        key, sep, rest = stripped.partition(":")
        if not sep:
            raise ValueError(f"{path}:{idx + 1}: invalid YAML line: {stripped}")
        key = key.strip()
        if isinstance(parent, dict):
            if rest.strip():
                parent[key] = parse_scalar(rest)
            else:
                container = _infer_next_container(lines, idx, indent)
                parent[key] = container
                stack.append((indent, container))
    return root


def _infer_next_container(lines: list[str], idx: int, current_indent: int) -> Any:
    if idx + 1 >= len(lines):
        return {}
    next_line = lines[idx + 1]
    next_indent = len(next_line) - len(next_line.lstrip(" "))
    if next_indent <= current_indent:
        return {}
    return [] if next_line.lstrip(" ").startswith("- ") else {}


def validate_cases() -> dict[str, Any]:
    missing = []
    present = []
    for case_id in EXPECTED_REFERENCE_CASES:
        case_path = CASES_DIR / f"{case_id}.yaml"
        if not case_path.is_file():
            missing.append(case_id)
        else:
            raw = case_path.read_text(encoding="utf-8")
            if f"id: {case_id}" not in raw and f'id: "{case_id}"' not in raw:
                missing.append(f"{case_id} (mismatched id field)")
            else:
                present.append(case_id)
    return {
        "total_expected": len(EXPECTED_REFERENCE_CASES),
        "present": len(present),
        "missing": missing,
        "passed": len(missing) == 0,
    }


def validate_eval_manifests() -> dict[str, Any]:
    requests_doc = load_simple_yaml(EVAL_DIR / "requests.yaml")
    juice_doc = load_simple_yaml(EVAL_DIR / "juice_shop_expected.yaml")
    scenarios = requests_doc.get("scenarios", [])
    expected_ids = {
        "static_l1_read",
        "saas_l2_full",
        "shop_undeclared_payment_forces_l3",
        "api_cors_and_auth",
        "admin_area_isolation",
        "read_mode_post_rejection_and_budget",
        "shared_vs_split_llm_telemetry",
        "juice_shop_criterion_10",
    }
    found_ids = {s.get("id") for s in scenarios if isinstance(s, dict)}
    missing_scenarios = sorted(expected_ids - found_ids)
    defects = juice_doc.get("expected_defects", [])
    return {
        "scenario_count": len(scenarios),
        "missing_scenarios": missing_scenarios,
        "juice_shop_expected_count": len(defects),
        "passed": len(missing_scenarios) == 0 and len(defects) >= 6,
    }


def run_rust_eval_tests() -> dict[str, Any]:
    cmd = [
        "cargo",
        "test",
        "-p",
        "qa-server",
        "--test",
        "eval_done_criteria",
        "--locked",
    ]
    proc = subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True, check=False)
    passed_match = re.findall(r"test result: ok\. (\d+) passed; 0 failed", proc.stdout)
    passed_count = sum(int(n) for n in passed_match)
    return {
        "command": " ".join(cmd),
        "exit_code": proc.returncode,
        "tests_passed": passed_count,
        "passed": proc.returncode == 0 and passed_count > 0,
        "tail": (proc.stdout + "\n" + proc.stderr).splitlines()[-20:],
    }


def score_run_json(run_json_path: Path, baseline: dict[str, Any] | None = None) -> dict[str, Any]:
    data = json.loads(run_json_path.read_text(encoding="utf-8"))
    verdicts = data.get("verdicts", [])
    models = data.get("models", {})
    role_hashes = data.get("role_pack_hashes", {})

    r1 = 15 if isinstance(role_hashes, dict) and len(role_hashes) >= 1 else 0
    r2 = 20 if not data.get("doc_coverage_incomplete", False) else 10
    r3 = 25 if all(v.get("rule_id") or v.get("case_id") for v in verdicts) else 15
    r4 = 10 if (not data.get("doc_coverage_incomplete", False) and not data.get("report_fallback_used", False)) else 4
    report_path = run_json_path.parent / "report.html"
    report_html = report_path.read_text(encoding="utf-8") if report_path.is_file() else ""
    r5 = 20 if (report_html.lower().lstrip().startswith("<!doctype html>") and "<script" not in report_html.lower()) else 0
    r6 = 10 if isinstance(models, dict) and "shared_planner_model" in models else 0

    result: dict[str, Any] = {
        "run_id": data.get("run_id"),
        "state": data.get("state"),
        "tier": data.get("profile", {}).get("tier"),
        "models": models,
        "score": r1 + r2 + r3 + r4 + r5 + r6,
        "breakdown": {"R1": r1, "R2": r2, "R3": r3, "R4": r4, "R5": r5, "R6": r6},
    }

    if baseline is not None:
        failing_rules = {
            v.get("rule_id")
            for v in verdicts
            if v.get("status") in ("fail", "Fail", "needs_review", "NeedsReview") and v.get("rule_id")
        }
        expected_defects = baseline.get("expected_defects", [])
        found = [d["id"] for d in expected_defects if d.get("rule_id") in failing_rules]
        missed = [d["id"] for d in expected_defects if d.get("rule_id") not in failing_rules]
        rate = len(found) / len(expected_defects) if expected_defects else 1.0
        result["juice_shop"] = {
            "found": len(found),
            "missed": len(missed),
            "missed_ids": missed,
            "detection_rate": round(rate, 3),
        }
    return result


def run_live_ollama(model: str, doc_path: Path, out_dir: Path) -> dict[str, Any]:
    env = os.environ.copy()
    if Path(r"D:\Ollama\models").is_dir() and "OLLAMA_MODELS" not in env:
        env["OLLAMA_MODELS"] = r"D:\Ollama\models"
    env.setdefault("OLLAMA_HOST", "http://127.0.0.1:11434")

    toml_path = out_dir / "eval-ollama.qa.toml"
    out_dir.mkdir(parents=True, exist_ok=True)
    toml_path.write_text(
        f'[model.default]\nprovider = "ollama"\nmodel = "{model}"\ntemperature = 0.1\nmax_tokens = 4096\n',
        encoding="utf-8",
    )
    cmd = [
        "cargo",
        "run",
        "-p",
        "qa-server",
        "--bin",
        "qa",
        "--locked",
        "--",
        "run",
        "--doc",
        str(doc_path),
        "--config",
        str(toml_path),
        "--out",
        str(out_dir),
    ]
    proc = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True, check=False)
    runs = sorted(out_dir.glob("*/run.json"), key=lambda p: p.stat().st_mtime, reverse=True)
    scored = score_run_json(runs[0]) if runs else {"error": "no run.json generated"}
    return {
        "model": model,
        "exit_code": proc.returncode,
        "scored": scored,
        "stdout_tail": proc.stdout.splitlines()[-15:],
        "stderr_tail": proc.stderr.splitlines()[-15:],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Run tester_bot golden evaluation suite.")
    parser.add_argument(
        "--mode",
        choices=["offline", "ollama", "juice-shop"],
        default="offline",
        help="Evaluation execution mode (default: offline)",
    )
    parser.add_argument("--model", default="CyberCrew/notmythos-8b:latest")
    parser.add_argument("--doc", type=Path, default=ROOT / "templates" / "qa-doc.md")
    parser.add_argument("--out", type=Path, default=None)
    parser.add_argument("--skip-cargo", action="store_true")
    args = parser.parse_args()

    scorecard: dict[str, Any] = {
        "mode": args.mode,
        "rubric": str(EVAL_DIR / "RUBRIC.md"),
        "reference_cases": validate_cases(),
        "manifests": validate_eval_manifests(),
    }

    overall_ok = scorecard["reference_cases"]["passed"] and scorecard["manifests"]["passed"]

    if args.mode == "offline":
        if not args.skip_cargo:
            rust_res = run_rust_eval_tests()
            scorecard["rust_eval_done_criteria"] = rust_res
            overall_ok = overall_ok and rust_res["passed"]
    elif args.mode == "ollama":
        target_out = args.out or (ROOT / "qa-runs" / "eval-ollama")
        live = run_live_ollama(args.model, args.doc, target_out)
        scorecard["live_ollama"] = live
        overall_ok = overall_ok and (live["exit_code"] in (0, 1))
    elif args.mode == "juice-shop":
        target_out = args.out or (ROOT / "qa-runs" / "eval-juice-shop")
        baseline = load_simple_yaml(EVAL_DIR / "juice_shop_expected.yaml")
        run_jsons = list(target_out.glob("*/run.json"))
        if run_jsons:
            scorecard["juice_shop"] = score_run_json(run_jsons[0], baseline)
        else:
            scorecard["juice_shop"] = {
                "note": "Start OWASP Juice Shop on http://localhost:3000 and point --out to a completed qa-runs folder, or run offline CI parity via --mode offline."
            }

    scorecard["overall_passed"] = overall_ok
    text = json.dumps(scorecard, indent=2)
    print(text)
    return 0 if overall_ok else 1


if __name__ == "__main__":
    sys.exit(main())
