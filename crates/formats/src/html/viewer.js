"use strict";
// Read-only viewer. Every plan string reaches the page through textContent or an attribute,
// never through innerHTML.
const plan = JSON.parse(document.getElementById("plan-data").textContent);
const tasks = plan.tasks;
const DAY = 86400000, ROW = 30, HEAD = 44;
const SCALES = { day: 34, week: 13, month: 4 };
const SVG = "http://www.w3.org/2000/svg";
const view = document.getElementById("view");
const byId = new Map(tasks.map((task, index) => [task.id, index]));
const holidays = new Set(plan.holidays);
const openings = new Set(plan.openings);
const state = { scale: "day", query: "", criticalOnly: false, collapsed: new Set(), selected: null };

// The exported timestamps are project wall times. Use UTC fields as a
// uniform calendar grid so a local clock change cannot move a bar or link.
const parse = (text) => (text ? new Date(text + "Z") : null);
function localWallTime() {
  const now = new Date();
  return now.getTime() - now.getTimezoneOffset() * 60000;
}
const key = (date) =>
  `${date.getUTCFullYear()}-${String(date.getUTCMonth() + 1).padStart(2, "0")}-${String(date.getUTCDate()).padStart(2, "0")}`;
const longDate = (text) =>
  text ? `${parse(text).toLocaleDateString(undefined, { timeZone: "UTC", weekday: "short", day: "2-digit", month: "short", year: "numeric" })} ${text.slice(11)}` : "—";
const shortDate = (text) =>
  text ? parse(text).toLocaleDateString(undefined, { timeZone: "UTC", day: "2-digit", month: "short" }) : "—";
function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

const scheduled = tasks.flatMap((task) => [task.start, task.finish]).filter(Boolean).map(parse);
const first = new Date(scheduled.length ? Math.min(...scheduled) : localWallTime());
first.setUTCHours(0, 0, 0, 0);
first.setUTCDate(first.getUTCDate() - 2);
const last = new Date(scheduled.length ? Math.max(...scheduled) : localWallTime());
last.setUTCHours(0, 0, 0, 0);
last.setUTCDate(last.getUTCDate() + 5);
const days = Math.round((last - first) / DAY);
state.scale = days > 400 ? "month" : days > 120 ? "week" : "day";

function timeX(text, px) {
  return ((parse(text) - first) / DAY) * px;
}

function eachDay(visit) {
  const date = new Date(first);
  for (let index = 0; index < days; index++) {
    visit(new Date(date), index);
    date.setUTCDate(date.getUTCDate() + 1);
  }
}

function visibleRows() {
  const query = state.query.trim().toLowerCase();
  const filtered = query || state.criticalOnly;
  return tasks.flatMap((task, index) => {
    if (filtered) {
      const text = `${task.outline} ${task.id} ${task.name} ${task.resources}`.toLowerCase();
      return (!query || text.includes(query)) && (!state.criticalOnly || task.critical) ? [index] : [];
    }
    for (let parent = task.parent; parent != null; parent = tasks[parent].parent) {
      if (state.collapsed.has(tasks[parent].id)) return [];
    }
    return [index];
  });
}

function headRow(px, width) {
  const row = el("div", "row head");
  const cells = el("div", "cells");
  for (const label of ["ID", "Task name", "Duration", "Start", "Finish", "%"]) cells.append(el("div", null, label));
  const chart = el("div", "chart");
  chart.style.width = `${width}px`;
  const scale = (className, text, index) => {
    const mark = el("div", `scale ${className}`, text);
    mark.style.left = `${index * px}px`;
    chart.append(mark);
  };
  eachDay((date, index) => {
    const monthStart = date.getUTCDate() === 1 || index === 0;
    if (state.scale === "month") {
      if ((date.getUTCMonth() === 0 && date.getUTCDate() === 1) || index === 0) scale("major", String(date.getUTCFullYear()), index);
      if (date.getUTCDate() === 1) scale("minor", date.toLocaleDateString(undefined, { timeZone: "UTC", month: "short" }), index);
    } else {
      if (monthStart) scale("major", date.toLocaleDateString(undefined, { timeZone: "UTC", month: "short", year: "numeric" }), index);
      if (state.scale === "day" || date.getUTCDay() === 1) scale("minor", String(date.getUTCDate()), index);
    }
  });
  row.append(cells, chart);
  return row;
}

function taskRow(index, px, width) {
  const task = tasks[index];
  const row = el("div", `row task ${task.kind}${task.active ? "" : " inactive"}${state.selected === index ? " selected" : ""}`);
  row.dataset.index = index;
  row.title = task.name;
  const cells = el("div", "cells");
  const name = el("div", "name");
  name.style.paddingLeft = `${6 + task.depth * 16}px`;
  if (task.kind === "summary") {
    const open = !state.collapsed.has(task.id);
    const toggle = el("button", "toggle", open ? "▾" : "▸");
    toggle.type = "button";
    toggle.setAttribute("aria-label", open ? "Collapse summary" : "Expand summary");
    toggle.setAttribute("aria-expanded", String(open));
    toggle.addEventListener("click", (event) => {
      event.stopPropagation();
      state.collapsed.has(task.id) ? state.collapsed.delete(task.id) : state.collapsed.add(task.id);
      render();
    });
    name.append(toggle);
  }
  name.append(el("span", "label", task.name));
  cells.append(
    el("div", "id", String(task.id)), name, el("div", "num", task.duration),
    el("div", null, shortDate(task.start)), el("div", null, shortDate(task.finish)),
    el("div", "num", task.start ? `${task.percent}%` : ""),
  );
  const chart = el("div", "chart");
  chart.style.width = `${width}px`;
  const label = (left, text) => {
    const node = el("div", "bar-label", text);
    node.style.left = `${left + 6}px`;
    chart.append(node);
  };
  const critical = task.critical ? " critical" : "";
  if (!task.start) {
    label(0, task.kind === "milestone" ? "Unscheduled milestone" : "Unscheduled");
  } else if (task.kind === "milestone") {
    const mark = el("div", `diamond${critical}`);
    mark.style.left = `${timeX(task.finish, px)}px`;
    chart.append(mark);
    label(timeX(task.finish, px) + 4, shortDate(task.finish));
  } else {
    const bar = el("div", `bar ${task.kind === "summary" ? "summary" : ""}${task.mode === "Auto" ? "" : " manual"}${critical}`);
    bar.style.left = `${timeX(task.start, px)}px`;
    bar.style.width = `${Math.max(3, timeX(task.finish, px) - timeX(task.start, px))}px`;
    if (task.kind === "task" && task.percent > 0) {
      const done = el("div", "done");
      done.style.width = `${task.percent}%`;
      bar.append(done);
    }
    chart.append(bar);
    if (task.resources) label(timeX(task.finish, px), task.resources);
  }
  row.append(cells, chart);
  row.addEventListener("click", () => select(index));
  return row;
}

function backdrop(px, width, height) {
  const layer = el("div");
  layer.id = "layer";
  layer.style.width = `${width}px`;
  layer.style.height = `${height}px`;
  eachDay((date, index) => {
    const dayKey = key(date);
    if (openings.has(dayKey)) return;
    const holiday = holidays.has(dayKey);
    if (!holiday && plan.workingWeek[(date.getUTCDay() + 6) % 7]) return;
    const day = el("div", holiday ? "day holiday" : "day");
    day.style.left = `${index * px}px`;
    day.style.width = `${px}px`;
    layer.append(day);
  });
  const today = (localWallTime() - first) / DAY;
  if (today >= 0 && today <= days) {
    const line = el("div", "today");
    line.style.left = `${today * px}px`;
    line.title = "Today";
    layer.append(line);
  }
  return layer;
}

function links(rows, px, width) {
  const svg = document.createElementNS(SVG, "svg");
  svg.id = "links";
  svg.setAttribute("width", width);
  svg.setAttribute("height", rows.length * ROW);
  const position = new Map(rows.map((index, row) => [index, row]));
  rows.forEach((index, row) => {
    const task = tasks[index];
    if (!task.start) return;
    for (const { id, fromFinish, toFinish } of task.predecessors) {
      const source = byId.get(id);
      if (!position.has(source) || !tasks[source].finish) continue;
      const predecessor = tasks[source];
      const x1 = timeX(fromFinish || predecessor.kind === "milestone" ? predecessor.finish : predecessor.start, px);
      const x2 = timeX(toFinish || task.kind === "milestone" ? task.finish : task.start, px);
      const y1 = position.get(source) * ROW + ROW / 2, y2 = row * ROW + ROW / 2;
      const exit = x1 + (fromFinish ? 6 : -6);
      const approach = toFinish ? 1 : -1;
      const tip = x2 + approach, tail = x2 + approach * 6;
      const middle = (y1 + y2) / 2;
      const path = document.createElementNS(SVG, "path");
      path.setAttribute("d", `M${x1} ${y1}H${exit}V${middle}H${tail}V${y2}H${tip}M${tail} ${y2 - 4}L${tip} ${y2}L${tail} ${y2 + 4}`);
      if (task.critical && predecessor.critical) path.setAttribute("class", "critical");
      svg.append(path);
    }
  });
  return svg;
}

function render() {
  const px = SCALES[state.scale];
  const width = days * px;
  const rows = visibleRows();
  const scroll = [view.scrollLeft, view.scrollTop];
  const focusedToggle = document.activeElement?.closest(".toggle")?.closest(".row.task");
  view.replaceChildren(headRow(px, width), backdrop(px, width, rows.length * ROW), links(rows, px, width));
  for (const index of rows) view.append(taskRow(index, px, width));
  [view.scrollLeft, view.scrollTop] = scroll;
  if (focusedToggle) {
    view.querySelector(`[data-index="${focusedToggle.dataset.index}"] .toggle`)?.focus({ preventScroll: true });
  }
  document.getElementById("count").textContent = `${rows.length} of ${tasks.length} tasks`;
  for (const button of document.querySelectorAll("[data-scale]")) {
    button.setAttribute("aria-pressed", String(button.dataset.scale === state.scale));
  }
}

function select(index) {
  state.selected = index;
  for (const row of view.querySelectorAll(".row.task")) {
    row.classList.toggle("selected", Number(row.dataset.index) === index);
  }
  const task = tasks[index];
  const details = document.getElementById("details");
  const list = el("dl");
  const kind = task.kind[0].toUpperCase() + task.kind.slice(1);
  for (const [term, value] of [
    ["Outline", task.outline], ["Type", task.active ? kind : `${kind} · inactive`], ["Mode", task.mode],
    ["Start", longDate(task.start)], ["Finish", longDate(task.finish)], ["Duration", task.duration],
    ["% complete", `${task.percent}%`], ["Predecessors", task.links || "—"], ["Resources", task.resources || "—"],
    ["Total slack", task.slack ?? "—"], ["Critical", task.critical ? "Yes" : "No"], ["Deadline", longDate(task.deadline)],
  ]) {
    list.append(el("dt", null, term), el("dd", null, value));
  }
  details.replaceChildren(el("strong", null, `#${task.id} ${task.name}`), list);
}

document.getElementById("title").textContent = plan.name;
document.getElementById("exported").textContent =
  `· Exported ${longDate(plan.exported)} from JacaPlan. Nothing on this page can change the plan.`;
document.getElementById("span").textContent =
  `${longDate(plan.start)} → ${longDate(plan.finish)} · ${tasks.length} tasks`;
document.getElementById("search").addEventListener("input", (event) => {
  state.query = event.target.value;
  render();
});
document.getElementById("critical-only").addEventListener("change", (event) => {
  state.criticalOnly = event.target.checked;
  render();
});
document.getElementById("expand").addEventListener("click", () => {
  state.collapsed.clear();
  render();
});
document.getElementById("collapse").addEventListener("click", () => {
  tasks.forEach((task) => task.kind === "summary" && state.collapsed.add(task.id));
  render();
});
for (const button of document.querySelectorAll("[data-scale]")) {
  button.addEventListener("click", () => {
    state.scale = button.dataset.scale;
    render();
  });
}
view.addEventListener("keydown", (event) => {
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  const rows = visibleRows();
  const at = rows.indexOf(state.selected);
  const next = rows[Math.max(0, Math.min(rows.length - 1, at + (event.key === "ArrowDown" ? 1 : -1)))];
  if (next == null) return;
  event.preventDefault();
  select(next);
  view.querySelector(".row.selected")?.scrollIntoView({ block: "nearest" });
});
render();
