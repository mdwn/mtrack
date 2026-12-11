#!/bin/bash
# Copyright (C) 2026 Michael Wilson <mike@mdwn.dev>
#
# This program is free software: you can redistribute it and/or modify it under
# the terms of the GNU General Public License as published by the Free Software
# Foundation, version 3.
#
# This program is distributed in the hope that it will be useful, but WITHOUT
# ANY WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
# FOR A PARTICULAR PURPOSE. See the GNU General Public License for more details.
#
# You should have received a copy of the GNU General Public License along with
# this program. If not, see <https://www.gnu.org/licenses/>.
#
# Checks a Raspberry Pi Imager manifest made by packaging/pi-gen/imager-manifest.sh
# against Imager's own JSON schema, so a manifest Imager would refuse fails the
# image's build rather than a user's flash.
#
#   tests/pi-image/manifest.sh MANIFEST.rpi-imager-manifest
#
# The schema is fetched from Imager's repository at a fixed commit, so a change
# upstream changes this check only when the commit here is moved. Needs python3
# with jsonschema (apt install python3-jsonschema, or pip).
set -euo pipefail

if [ "$#" -ne 1 ]; then
    echo "usage: $0 MANIFEST" >&2
    exit 2
fi
manifest="$1"

IMAGER_COMMIT=59702384339f6096b9b84c98935384564a705fd1
schema_url="https://raw.githubusercontent.com/raspberrypi/rpi-imager/${IMAGER_COMMIT}/doc/json-schema/os-list-schema.json"

schema="$(mktemp)"
trap 'rm -f "$schema"' EXIT
curl -fsSL --retry 3 -o "$schema" "$schema_url"

python3 - "$schema" "$manifest" <<'PYTHON'
import json
import sys

import jsonschema

schema = json.load(open(sys.argv[1]))
manifest = json.load(open(sys.argv[2]))
validator = jsonschema.Draft7Validator(schema)
errors = sorted(validator.iter_errors(manifest), key=lambda e: list(e.path))
for error in errors:
    where = "/".join(str(p) for p in error.path) or "(top)"
    print(f"  FAIL  {where}: {error.message[:300]}", file=sys.stderr)
    # os_list entries are an anyOf, so the reason is in the context.
    for sub in error.context or []:
        sub_where = "/".join(str(p) for p in sub.absolute_path)
        print(f"        {sub_where}: {sub.message[:300]}", file=sys.stderr)
if errors:
    sys.exit(1)

entry = manifest["os_list"][0]
# Without this Imager lists the image and still greys customisation out.
if entry.get("init_format") != "cloudinit-rpi":
    print(f"  FAIL  init_format is {entry.get('init_format')!r}, not 'cloudinit-rpi'", file=sys.stderr)
    sys.exit(1)
print(f"  ok    {entry['name']}: valid against Imager's schema, customisation on (cloudinit-rpi)")
PYTHON
