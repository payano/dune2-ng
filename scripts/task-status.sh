#!/usr/bin/env bash
# Moves an issue on the project board with id PVT_kwHOAHqH1s4BvNkv to a status column, and
# optionally sets its place in the queue:
#   scripts/task-status.sh <issue number> <Backlog|Ready|"In progress"|Done> [order]
# Work in progress always has an assignee: "In progress" assigns the issue to the logged-in account, and
# Backlog or Ready removes that assignment. Closing an issue moves it to Done by itself (a board automation),
# so this is mostly for starting work and for changing the queue. Needs `gh` (logged in, with the `project` scope) and `jq`.
set -euo pipefail

if [[ $# -lt 2 || $# -gt 3 ]]; then
  echo "usage: $0 <issue number> <Backlog|Ready|\"In progress\"|Done> [order]" >&2
  exit 2
fi
issue=$1 status=$2 order=${3:-}
board=PVT_kwHOAHqH1s4BvNkv owner=payano repo=dune2-ng

fields=$(gh api graphql -f board="$board" -f query='
  query($board: ID!) { node(id: $board) { ... on ProjectV2 { fields(first: 50) { nodes {
    ... on ProjectV2FieldCommon { id name }
    ... on ProjectV2SingleSelectField { options { id name } } } } } } }' | jq '.data.node.fields.nodes')
status_field=$(jq -r '.[] | select(.name == "Status") | .id' <<<"$fields")
option=$(jq -r --arg s "$status" '.[] | select(.name == "Status") | .options[] | select(.name == $s) | .id' <<<"$fields")
if [[ -z $option ]]; then
  echo "no status column named \"$status\"" >&2
  exit 2
fi

found=$(gh api graphql -F number="$issue" -f query="
  query(\$number: Int!) { repository(owner: \"$owner\", name: \"$repo\") { issue(number: \$number) {
    id projectItems(first: 10) { nodes { id project { id } } } } } }" | jq '.data.repository.issue')
item=$(jq -r --arg b "$board" '.projectItems.nodes[] | select(.project.id == $b) | .id' <<<"$found")
if [[ -z $item ]]; then
  item=$(gh api graphql -f board="$board" -f issue="$(jq -r .id <<<"$found")" -f query='
    mutation($board: ID!, $issue: ID!) { addProjectV2ItemById(input: {projectId: $board, contentId: $issue}) {
      item { id } } }' | jq -r '.data.addProjectV2ItemById.item.id')
fi

gh project item-edit --project-id "$board" --id "$item" --field-id "$status_field" \
  --single-select-option-id "$option" >/dev/null
if [[ -n $order ]]; then
  order_field=$(jq -r '.[] | select(.name == "Order") | .id' <<<"$fields")
  gh project item-edit --project-id "$board" --id "$item" --field-id "$order_field" --number "$order" >/dev/null
fi
case $status in
  "In progress") gh issue edit "$issue" -R "$owner/$repo" --add-assignee @me >/dev/null ;;
  Backlog | Ready) gh issue edit "$issue" -R "$owner/$repo" --remove-assignee @me >/dev/null ;;
esac
echo "#$issue → $status${order:+ (order $order)}"
