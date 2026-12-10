#!/usr/bin/env python3
"""Copies every axis transform element of FlowJo workspaces into a case file.

    python3 -I tools/reference/transforms/wsp_transforms.py /tmp/transforms.json workspace.wsp [more.wsp or .zip ...]
    FLOWGO_TRANSFORM_CASES=/tmp/transforms.json cargo test --release -p flowgo-gate --test private_transforms -- --nocapture

A workspace keeps one element per parameter per sample in the Gating-ML
transformations namespace (transforms:linear, transforms:biex, ...). The case
file lists each distinct element once, with its attributes as text in file
order and the number of times it occurs. A .zip is searched for .wsp members,
which are read in place.

The case file comes from private lab data. It is refused inside the
repository. Standard library only.
"""

import collections
import json
import os
import re
import sys
import zipfile

REPO = os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', '..'))

ELEMENT = re.compile(rb'<(transforms:[A-Za-z_][\w.-]*)((?:\s+[\w:.-]+\s*=\s*"[^"]*")*)\s*/?>')
ATTRIBUTE = re.compile(rb'([\w:.-]+)\s*=\s*"([^"]*)"')


def elements(data):
    counts = collections.Counter()
    for match in ELEMENT.finditer(data):
        attributes = tuple((k.decode(), v.decode()) for k, v in ATTRIBUTE.findall(match.group(2)))
        counts[(match.group(1).decode(), attributes)] += 1
    return [
        {'element': element, 'attributes': [list(pair) for pair in attributes], 'count': count}
        for (element, attributes), count in sorted(counts.items())
    ]


def main(argv):
    if len(argv) < 3:
        sys.exit(__doc__)
    out = os.path.realpath(argv[1])
    if out == REPO or out.startswith(REPO + os.sep):
        sys.exit('The case file comes from private lab data. Write it outside the repository.')
    workspaces = []
    for path in argv[2:]:
        if zipfile.is_zipfile(path):
            with zipfile.ZipFile(path) as archive:
                for member in archive.namelist():
                    if member.lower().endswith('.wsp'):
                        workspaces.append(elements(archive.read(member)))
        else:
            with open(path, 'rb') as handle:
                workspaces.append(elements(handle.read()))
    # Workspaces are numbered, not named: file names can identify an experiment.
    document = {'workspaces': [{'name': f'workspace {i + 1}', 'elements': found} for i, found in enumerate(workspaces)]}
    with open(out, 'w', encoding='utf-8') as handle:
        json.dump(document, handle)
    for workspace in document['workspaces']:
        kinds = collections.Counter()
        for element in workspace['elements']:
            kinds[element['element']] += element['count']
        print(workspace['name'], dict(sorted(kinds.items())))


if __name__ == '__main__':
    main(sys.argv)
