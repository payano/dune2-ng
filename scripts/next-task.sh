#!/usr/bin/env bash
# Prints what to work on next, from the GitHub project board with id PVT_kwHOAHqH1s4BvNkv, for the
# logged-in GitHub account: its own work in progress first, then the Ready queue by its Order field.
# The next task is the first Ready item with no open blocker, no `decision` label and nobody else
# assigned; Ready items without an Order come last. Others' work in progress is listed so nobody
# starts it twice; work in progress with no assignee is flagged. Items labelled `decision` wait on the owner and are listed apart.
# Needs `gh` (logged in, with the `project` scope) and `jq`.
set -euo pipefail

board=PVT_kwHOAHqH1s4BvNkv

query='
query($board: ID!) {
  node(id: $board) {
    ... on ProjectV2 {
      items(first: 100) {
        nodes {
          status: fieldValueByName(name: "Status") { ... on ProjectV2ItemFieldSingleSelectValue { name } }
          order: fieldValueByName(name: "Order") { ... on ProjectV2ItemFieldNumberValue { number } }
          size: fieldValueByName(name: "Size") { ... on ProjectV2ItemFieldSingleSelectValue { name } }
          content {
            ... on Issue {
              number title state
              labels(first: 20) { nodes { name } }
              assignees(first: 5) { nodes { login } }
              issueDependenciesSummary { blockedBy }
            }
          }
        }
      }
    }
  }
}'

me=$(gh api user --jq .login)

gh api graphql -f query="$query" -f board="$board" | jq -r --arg me "$me" '
  [.data.node.items.nodes[]
   | select(.content.state == "OPEN")
   | {n: .content.number, title: .content.title, status: .status.name, order: .order.number,
      size: (.size.name // "?"), blocked: .content.issueDependenciesSummary.blockedBy,
      owner: ([.content.labels.nodes[].name] | index("decision") != null),
      assignees: [.content.assignees.nodes[].login]}]
  | map(. + {others: (.assignees - [$me])}) as $items
  | def line: "  #\(.n) \(.title) [\(.size)]"
      + (if .blocked > 0 then " (blocked by \(.blocked) open)" else "" end)
      + (if .owner then " (waits on owner)" else "" end)
      + (if .others != [] then " (taken by \(.others | join(", ")))" else "" end);
  ($items | map(select(.status == "In progress"))) as $doing
  | ($items | map(select(.status == "Ready")) | sort_by([.order == null, .order])) as $ready
  | ($ready | map(select(.blocked == 0 and (.owner | not) and .others == [])) | first) as $next
  | "Your work in progress (\($me)):",
    ($doing | map(select(.assignees | index($me)))[] | line),
    ($doing | map(select(.assignees == []))[] | line + " NOT ASSIGNED: take it with scripts/task-status.sh"),
    "",
    "Others\u0027 work in progress (leave it):", ($doing | map(select(.others != [] and (.assignees | index($me) | not)))[] | line),
    "",
    (if $next then "Next: #\($next.n) \($next.title)" else "Next: nothing free and unblocked in Ready" end),
    "",
    "Ready queue (by Order):",
    ($ready[] | "  \(if .order == null then "-" else .order | floor end)" + line
      + (if .order == null then " (no Order: set one on the board)" else "" end)),
    "",
    "Waiting on the owner (label decision):",
    ($items | map(select(.owner)) | sort_by(.order // 0)[] | line)'
