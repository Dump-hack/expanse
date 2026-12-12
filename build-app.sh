#!/bin/bash
exec "$(dirname "${BASH_SOURCE[0]}")/scripts/build-app.sh" "$@"
