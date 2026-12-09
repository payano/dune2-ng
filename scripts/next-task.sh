#!/usr/bin/env bash
# Prints what to work on next, from the GitHub project board with id PVT_kwHOAHqH1s4BvNkv:
# work in progress first, then the Ready queue by its Order field. The next task is the first Ready
# item with no open blocker. Items labelled `decision` wait on the owner and are listed apart.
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
              issueDependenciesSummary { blockedBy }
            }
          }
        }
      }
    }
  }
}'

gh api graphql -f query="$query" -f board="$board" | jq -r '
  [.data.node.items.nodes[]
   | select(.content.state == "OPEN")
   | {n: .content.number, title: .content.title, status: .status.name, order: .order.number,
      size: (.size.name // "?"), blocked: .content.issueDependenciesSummary.blockedBy,
      owner: ([.content.labels.nodes[].name] | index("decision") != null)}] as $items
  | def line: "  #\(.n) \(.title) [\(.size)]"
      + (if .blocked > 0 then " (blocked by \(.blocked) open)" else "" end)
      + (if .owner then " (waits on owner)" else "" end);
  ($items | map(select(.status == "Ready")) | sort_by(.order)) as $ready
  | ($ready | map(select(.blocked == 0 and (.owner | not))) | first) as $next
  | "In progress:", ($items | map(select(.status == "In progress"))[] | line),
    "",
    (if $next then "Next: #\($next.n) \($next.title)" else "Next: nothing unblocked in Ready" end),
    "",
    "Ready queue (by Order):", ($ready[] | "  \(.order | floor)" + line),
    "",
    "Waiting on the owner (label decision):",
    ($items | map(select(.owner)) | sort_by(.order // 0)[] | line)'
