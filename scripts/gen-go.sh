#!/usr/bin/env bash
# Regenera los stubs Go del contrato (clients/go/gen). El código generado se
# versiona para que `go build` no necesite protoc.
set -euo pipefail
cd "$(dirname "$0")/.."
exec scripts/dev.sh sh -euc '
  pkg=gnucash-api/clients/go/gen/gnucash/v1
  m=Mgnucash/v1/gnucash.proto=$pkg\;gnucashv1
  mkdir -p clients/go/gen
  protoc -I proto \
    --go_out=clients/go/gen --go_opt=module=gnucash-api/clients/go/gen --go_opt="$m" \
    --go-grpc_out=clients/go/gen --go-grpc_opt=module=gnucash-api/clients/go/gen --go-grpc_opt="$m" \
    gnucash/v1/gnucash.proto
'
