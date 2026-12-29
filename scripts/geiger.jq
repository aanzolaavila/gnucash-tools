# Uso de unsafe por crate del proyecto (los que tienen fuente local).
def used: [.unsafety.used | .[] | .unsafe_] | add;
def ours: .package.id.source == null
          or (.package.id.source | tostring | test("^path\\+|\"Path\""));
def allowed: ["gnucash-sys", "gnucash"];

[.packages[] | select(ours)
  | {name: .package.id.name, unsafe: used, forbids: .unsafety.forbids_unsafe}] as $ours
| ([.packages[] | select(ours | not) | select(used > 0)] | length) as $deps
| ($ours | map(select(.unsafe > 0 and (.name | IN(allowed[]) | not)))) as $bad
| ($ours | map(select((.name | IN("gnucash-server", "gnucash-tui", "gnucash-mcp")) and (.forbids | not)))) as $noforbid
| ($ours[] | "\(.name): \(.unsafe) usos de unsafe\(if .forbids then " (forbid(unsafe_code))" else "" end)"),
  "dependencias externas con unsafe: \($deps)",
  if ($bad | length) > 0 then
    ("ERROR: unsafe fuera de gnucash/gnucash-sys: \($bad | map(.name) | join(", "))\n" | halt_error(1))
  elif ($noforbid | length) > 0 then
    ("ERROR: \($noforbid | map(.name) | join(", ")) no declara #![forbid(unsafe_code)]\n" | halt_error(1))
  else "OK: unsafe confinado a gnucash y gnucash-sys" end
