#!/usr/bin/env python3
"""Static security & policy validator for GitHub Actions workflows.

Checks every .github/workflows/*.yml|*.yaml file for:
- Valid YAML syntax (via PyYAML if installed, plus line-level structural checks)
- Top-level least-privilege `permissions:` (read-only; no write permissions)
- Top-level `concurrency:` with `cancel-in-progress`
- Absence of `pull_request_target`
- No self-hosted runners (`runs-on: self-hosted`)
- Every third-party `uses:` pinned by full 40-character hexadecimal commit SHA
- Every job defines an explicit `timeout-minutes`
- Cargo commands pass `--locked` (excluding `cargo fmt`) and npm uses `npm ci` (no `npm install`)
"""

from __future__ import annotations

import pathlib
import re
import sys

try:
    import yaml  # type: ignore
except ImportError:
    yaml = None

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
WORKFLOWS_DIR = REPO_ROOT / ".github" / "workflows"

SHA_USES_RE = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_./-]+)?@[0-9a-f]{40}$")
LOCAL_USES_RE = re.compile(r"^\./")
UNSAFE_CARGO_RE = re.compile(r"\bcargo\s+(?:\+\S+\s+)?(?:check|build|test|clippy)\b")
NPM_INSTALL_RE = re.compile(r"\bnpm(?:\.cmd)?\s+(?:--prefix\s+\S+\s+)?install\b")


def validate_with_yaml(path: pathlib.Path, text: str) -> list[str]:
    errors: list[str] = []
    data = yaml.safe_load(text)
    if not isinstance(data, dict):
        return [f"{path.name}: workflow root must be a YAML mapping"]

    # PyYAML parses unquoted `on:` as boolean True in YAML 1.1.
    triggers = data.get("on", data.get(True))
    if not triggers:
        errors.append(f"{path.name}: missing top-level 'on:' trigger block")
    elif isinstance(triggers, dict) and "pull_request_target" in triggers:
        errors.append(f"{path.name}: forbidden trigger 'pull_request_target'")
    elif isinstance(triggers, list) and "pull_request_target" in triggers:
        errors.append(f"{path.name}: forbidden trigger 'pull_request_target'")

    perms = data.get("permissions")
    if not isinstance(perms, dict) or not perms:
        errors.append(f"{path.name}: missing top-level least-privilege 'permissions:' mapping")
    else:
        for scope, level in perms.items():
            if level not in ("read", "none"):
                errors.append(f"{path.name}: non-read permission '{scope}: {level}'")

    conc = data.get("concurrency")
    if not isinstance(conc, dict) or "group" not in conc or "cancel-in-progress" not in conc:
        errors.append(f"{path.name}: missing top-level 'concurrency:' with 'group' and 'cancel-in-progress'")

    jobs = data.get("jobs")
    if not isinstance(jobs, dict) or not jobs:
        errors.append(f"{path.name}: missing or empty 'jobs:' mapping")
        return errors

    for job_id, job in jobs.items():
        if not isinstance(job, dict):
            errors.append(f"{path.name}: job '{job_id}' must be a mapping")
            continue

        if "timeout-minutes" not in job:
            errors.append(f"{path.name}: job '{job_id}' missing explicit 'timeout-minutes'")

        runs_on = job.get("runs-on")
        if isinstance(runs_on, str) and "self-hosted" in runs_on:
            errors.append(f"{path.name}: job '{job_id}' must not use self-hosted runners")
        elif isinstance(runs_on, list) and any("self-hosted" in str(r) for r in runs_on):
            errors.append(f"{path.name}: job '{job_id}' must not use self-hosted runners")

        job_perms = job.get("permissions")
        if isinstance(job_perms, dict):
            for scope, level in job_perms.items():
                if level not in ("read", "none"):
                    errors.append(f"{path.name}: job '{job_id}' non-read permission '{scope}: {level}'")

        steps = job.get("steps", [])
        if not isinstance(steps, list):
            errors.append(f"{path.name}: job '{job_id}' steps must be a list")
            continue

        for idx, step in enumerate(steps, start=1):
            if not isinstance(step, dict):
                continue
            uses = step.get("uses")
            if isinstance(uses, str):
                ref = uses.strip()
                if not LOCAL_USES_RE.match(ref) and not SHA_USES_RE.match(ref):
                    errors.append(
                        f"{path.name}: job '{job_id}' step {idx} uses unpinned action '{ref}' "
                        "(must pin to 40-char commit SHA)"
                    )
            run_cmd = step.get("run")
            if isinstance(run_cmd, str):
                for line in run_cmd.splitlines():
                    stripped = line.strip()
                    if not stripped or stripped.startswith("#"):
                        continue
                    if UNSAFE_CARGO_RE.search(stripped) and "--locked" not in stripped:
                        errors.append(
                            f"{path.name}: job '{job_id}' step {idx} cargo command missing '--locked': {stripped}"
                        )
                    if NPM_INSTALL_RE.search(stripped):
                        errors.append(
                            f"{path.name}: job '{job_id}' step {idx} uses 'npm install' instead of 'npm ci': {stripped}"
                        )

    return errors


def validate_fallback_lines(path: pathlib.Path, text: str) -> list[str]:
    errors: list[str] = []
    if "pull_request_target" in text:
        errors.append(f"{path.name}: forbidden trigger 'pull_request_target'")
    if "self-hosted" in text:
        errors.append(f"{path.name}: forbidden 'self-hosted' runner")
    if "permissions:" not in text:
        errors.append(f"{path.name}: missing 'permissions:'")
    if "concurrency:" not in text:
        errors.append(f"{path.name}: missing 'concurrency:'")
    if "timeout-minutes:" not in text:
        errors.append(f"{path.name}: missing 'timeout-minutes:'")
    for lineno, line in enumerate(text.splitlines(), start=1):
        m = re.match(r"^\s*-?\s*uses:\s*([^\s#]+)", line)
        if m:
            ref = m.group(1).strip("'\"")
            if not LOCAL_USES_RE.match(ref) and not SHA_USES_RE.match(ref):
                errors.append(f"{path.name}:{lineno}: unpinned action '{ref}'")
    return errors


def main() -> int:
    if not WORKFLOWS_DIR.is_dir():
        print(f"error: workflows directory not found: {WORKFLOWS_DIR}", file=sys.stderr)
        return 1

    files = sorted(list(WORKFLOWS_DIR.glob("*.yml")) + list(WORKFLOWS_DIR.glob("*.yaml")))
    if not files:
        print(f"error: no workflow files found in {WORKFLOWS_DIR}", file=sys.stderr)
        return 1

    all_errors: list[str] = []
    for path in files:
        text = path.read_text(encoding="utf-8")
        if yaml is not None:
            all_errors.extend(validate_with_yaml(path, text))
        else:
            all_errors.extend(validate_fallback_lines(path, text))

    if all_errors:
        for err in all_errors:
            print(f"FAIL {err}", file=sys.stderr)
        return 1

    mode = "PyYAML + policy checks" if yaml is not None else "line-level policy checks (PyYAML not installed)"
    print(f"OK validated {len(files)} workflow(s) ({mode}): {', '.join(f.name for f in files)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
