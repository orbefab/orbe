// Reports how long a CI run took, and warns when it is over the budget below.
// Usage: node scripts/ci-budget.mjs
// CI's `time budget` job runs this after the other jobs. It reads this run's jobs from the
// GitHub API with the job's own token, writes the wall time, the machine minutes and the
// slowest job to the step summary, and prints a `::warning::` when either time is over its
// budget. It exits 0 whatever happens, a failed API call too, so it cannot fail CI.
//
// The wall time runs from the first job's creation to the last job's end. The machine minutes
// add up each job from its start to its end. So when GitHub has no free runner, the wait adds
// to the wall time and not to the machine minutes. The report names the longest wait, which
// tells a slow queue from slow jobs. A run with jobs run again reports with no warning, since
// its wall time holds the time between the attempts.
import { appendFileSync } from "node:fs";
import { pathToFileURL } from "node:url";

// Minutes: what a full run measures, plus 25%. Main and nightly also run the Rust tests on x64
// and the vite preview and Firefox/WebKit jobs. A change that raises one says why in its PR.
export const BUDGETS = {
  "pull request": { wall: 10.5, machine: 100 },
  main: { wall: 12.5, machine: 150 },
};

const minutes = (from, to) => (Date.parse(to) - Date.parse(from)) / 60_000;

// The report on `jobs`, as the API lists them, for a run of this event and attempt. A job that
// was skipped or has not ended is left out, this script's own among them. Returns null when
// none is left.
export function report(jobs, event, attempt = 1) {
  const ran = jobs.filter((job) => job.conclusion !== "skipped" && job.started_at && job.completed_at);
  if (ran.length === 0) return null;
  const longest = (time) => ran.reduce((a, b) => (time(b) > time(a) ? b : a));
  const took = (job) => minutes(job.started_at, job.completed_at);
  const waited = (job) => minutes(job.created_at, job.started_at);
  const first = ran.reduce((a, b) => (Date.parse(b.created_at) < Date.parse(a.created_at) ? b : a));
  const last = ran.reduce((a, b) => (Date.parse(b.completed_at) > Date.parse(a.completed_at) ? b : a));
  const wall = minutes(first.created_at, last.completed_at);
  const machine = ran.reduce((sum, job) => sum + took(job), 0);
  const slowest = longest(took);
  const queued = longest(waited);
  const kind = event === "pull_request" ? "pull request" : "main";
  const budget = BUDGETS[kind];
  const lines = [
    `Wall time ${wall.toFixed(1)} min (${kind} budget ${budget.wall})`,
    `Machine time ${machine.toFixed(1)} min over ${ran.length} jobs (${kind} budget ${budget.machine})`,
    `Slowest job: ${slowest.name}, ${took(slowest).toFixed(1)} min`,
    `Longest wait for a runner: ${queued.name}, ${waited(queued).toFixed(1)} min. Waiting counts in the wall time only`,
  ];
  const warnings = [];
  if (attempt > 1) {
    lines.push(`Attempt ${attempt}, so neither time is held to its budget`);
  } else {
    if (wall > budget.wall) warnings.push(`This run took ${wall.toFixed(1)} min, over the ${budget.wall} min budget for a ${kind} run. The longest wait for a runner was ${waited(queued).toFixed(1)} min.`);
    if (machine > budget.machine) warnings.push(`This run used ${machine.toFixed(1)} machine minutes, over the ${budget.machine} min budget for a ${kind} run.`);
  }
  return { lines, warnings };
}

async function main() {
  const { GITHUB_API_URL, GITHUB_REPOSITORY, GITHUB_RUN_ID, GITHUB_RUN_ATTEMPT, GITHUB_EVENT_NAME, GITHUB_TOKEN, GITHUB_STEP_SUMMARY } = process.env;
  const url = `${GITHUB_API_URL}/repos/${GITHUB_REPOSITORY}/actions/runs/${GITHUB_RUN_ID}/attempts/${GITHUB_RUN_ATTEMPT}/jobs?per_page=100`;
  const answer = await fetch(url, {
    headers: { authorization: `Bearer ${GITHUB_TOKEN}`, accept: "application/vnd.github+json" },
    signal: AbortSignal.timeout(20_000),
  });
  if (!answer.ok) throw new Error(`the GitHub API answered ${answer.status}`);
  const { jobs } = await answer.json();
  const result = report(jobs, GITHUB_EVENT_NAME, Number(GITHUB_RUN_ATTEMPT));
  if (result === null) throw new Error("no job of this run has ended");
  for (const line of result.lines) console.log(line);
  for (const warning of result.warnings) console.log(`::warning title=CI time budget::${warning}`);
  if (GITHUB_STEP_SUMMARY) {
    const text = [...result.lines, ...result.warnings.map((warning) => `**Over budget.** ${warning}`)];
    appendFileSync(GITHUB_STEP_SUMMARY, `### CI time\n\n${text.map((line) => `- ${line}\n`).join("")}`);
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    await main();
  } catch (error) {
    console.log(`ci-budget: no report, because ${error.message}`);
  }
}
