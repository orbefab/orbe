// Tests scripts/ci-budget.mjs: its arithmetic on a made-up run, and that it exits 0 when the
// API does not answer. scripts/check.sh lint runs this.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { BUDGETS, report } from "./ci-budget.mjs";

// A job created, started and ended at these minutes of an hour.
const job = (name, created, started, ended, conclusion = "success") => {
  const at = (minute) => (minute === null ? null : new Date(Date.UTC(2026, 0, 1, 0, 0, minute * 60)).toISOString());
  return { name, conclusion, created_at: at(created), started_at: at(started), completed_at: at(ended) };
};

test("wall time spans the run, machine time adds the jobs up, and a wait counts in the first only", () => {
  const jobs = [
    job("scope", 0, 0.5, 1),
    job("lint", 1, 1, 4),
    job("rust", 1, 3, 8.5, "failure"),
    job("engines", 1, 1, 1, "skipped"),
    job("time budget", 8.5, 8.6, null, null),
  ];
  assert.deepEqual(report(jobs, "pull_request"), {
    lines: [
      `Wall time 8.5 min (pull request budget ${BUDGETS["pull request"].wall})`,
      `Machine time 9.0 min over 3 jobs (pull request budget ${BUDGETS["pull request"].machine})`,
      "Slowest job: rust, 5.5 min",
      "Longest wait for a runner: rust, 2.0 min. Waiting counts in the wall time only",
    ],
    warnings: [],
  });
});

test("each time past its own budget warns, and a time at the budget does not", () => {
  for (const [event, kind] of [["pull_request", "pull request"], ["push", "main"], ["schedule", "main"]]) {
    const { wall, machine } = BUDGETS[kind];
    const warnings = (jobs) => report(jobs, event).warnings;
    assert.deepEqual(warnings([job("a", 0, 0, wall)]), []);
    const [slow, ...rest] = warnings([job("a", 0, 1, wall + 1)]);
    assert.ok(slow.startsWith(`This run took ${(wall + 1).toFixed(1)} min, over the ${wall} min budget for a ${kind} run. `), slow);
    assert.match(slow, /longest wait for a runner was 1\.0 min/);
    assert.deepEqual(rest, []);
    const many = Array.from({ length: 50 }, (_, i) => job(`${i}`, 0, 0, machine / 50));
    assert.deepEqual(warnings(many), []);
    const [heavy, ...others] = warnings([...many, job("one more", 0, 0, 1)]);
    assert.ok(heavy.startsWith(`This run used ${(machine + 1).toFixed(1)} machine minutes, over the ${machine} min budget for a ${kind} run.`), heavy);
    assert.deepEqual(others, []);
  }
});

test("a run with jobs run again never warns, and a run with no ended job has no report", () => {
  const again = report([job("a", 0, 0, 500)], "push", 2);
  assert.deepEqual(again.warnings, []);
  assert.match(again.lines.at(-1), /^Attempt 2/);
  assert.equal(report([job("a", 0, null, null, null)], "push"), null);
});

test("it exits 0 and says why when the API does not answer", () => {
  const env = { ...process.env, GITHUB_API_URL: "http://127.0.0.1:1", GITHUB_REPOSITORY: "a/b", GITHUB_RUN_ID: "1", GITHUB_RUN_ATTEMPT: "1", GITHUB_EVENT_NAME: "push", GITHUB_TOKEN: "" };
  const run = spawnSync(process.execPath, [new URL("./ci-budget.mjs", import.meta.url).pathname], { env, encoding: "utf8" });
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stdout, /^ci-budget: no report, because /);
});
