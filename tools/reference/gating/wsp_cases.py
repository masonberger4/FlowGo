"""Turn a FlowJo 10 workspace (.wsp) into a case file for the private gating check.

A FlowJo workspace stores its own results: an event count on every population and a
value on every statistic. This script copies the gates, the axis scales and those
stored results of every sample into one JSON file, next to the path of each sample's
FCS file. The Rust test crates/flowgo-gate/tests/private_workspaces.rs then gates the
FCS files itself and compares its numbers with FlowJo's.

    python3 -I tools/reference/gating/wsp_cases.py OUT.json \\
        --wsp "Plate 1.wsp" --manifest manifest.csv \\
        --wsp 30-Jul-2026.wsp --fcs-dir /path/to/unpacked/fcs

--look in place of --wsp takes a workspace whose gates are known not to be a standard
for automatic ones: tests/private_autogate.rs then prints how far apart they are and
sets no floor.

Each --wsp is followed by where its FCS files are: --manifest, a CSV with the columns
path, plate_id, well and begin (matched on $PLATEID, $WELLID and $BEGINDATETIME), or
--fcs-dir, a folder searched for the sample's $FIL name.

The case file holds private lab data. It is refused inside the repository. Needs lxml.
Polygon gates are what the sample data has exercised; the rectangle and ellipse
branches follow the file format as the open-source readers describe it, untested.
"""
import csv, json, os, re, sys
from lxml import etree

NS = {'gating': 'http://www.isac-net.org/std/Gating-ML/v2.0/gating',
      'data-type': 'http://www.isac-net.org/std/Gating-ML/v2.0/datatypes'}
REPO = os.path.realpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', '..', '..'))


def q(ns, name): return '{%s}%s' % (NS[ns], name)
def local(tag): return re.sub(r'\{.*\}', '', tag)
def attrs(node): return {local(k): v for k, v in node.attrib.items()}
def num(text): return None if text in (None, '') else float(text)


def scales(node):
    out = {}
    for t in (node if node is not None else []):
        a = attrs(t)
        name = t.find(q('data-type', 'parameter')).get(q('data-type', 'name'))
        kind = local(t.tag)
        if kind == 'linear':
            out[name] = {'kind': 'linear', 'min': float(a['minRange']), 'max': float(a['maxRange'])}
        elif kind == 'biex':
            out[name] = {'kind': 'biex', 'pos': float(a['pos']), 'neg': float(a['neg']),
                         'width': float(a['width']), 'max': float(a['maxRange'])}
        else:
            out[name] = {'kind': kind}
    return out


def gate(node):
    a = attrs(node)
    dims = node.findall(q('gating', 'dimension'))
    names = [d.find(q('data-type', 'fcs-dimension')).get(q('data-type', 'name')) for d in dims]
    out = {'resolution': int(a.get('gateResolution', 256)), 'inverted': a.get('eventsInside', '1') == '0',
           'x': names[0], 'y': names[1] if len(names) > 1 else None}
    point = lambda v: [float(c.get(q('data-type', 'value'))) for c in v.findall(q('gating', 'coordinate'))]
    kind = local(node.tag)
    if kind == 'PolygonGate':
        out.update(type='polygon', vertices=[point(v) for v in node.findall(q('gating', 'vertex'))])
    elif kind == 'RectangleGate':
        ends = [(num(d.get(q('gating', 'min'))), num(d.get(q('gating', 'max')))) for d in dims]
        out.update(type='rectangle', x_min=ends[0][0], x_max=ends[0][1],
                   y_min=ends[1][0] if len(ends) > 1 else None, y_max=ends[1][1] if len(ends) > 1 else None)
    elif kind == 'EllipsoidGate':
        foci = [point(v) for v in node.findall(q('gating', 'foci') + '/' + q('gating', 'vertex'))]
        distance = node.find(q('gating', 'distance'))
        out.update(type='ellipse', foci=foci, distance=float(distance.get(q('data-type', 'value'))))
    else:
        out.update(type=kind)
    return out


def statistics(node):
    # 'text' is the value exactly as FlowJo wrote it, for a digit-for-digit comparison.
    return [{'name': s.get('name'), 'parameter': s.get('id') or None, 'value': num(s.get('value')),
             'text': s.get('value'), 'percent': num(s.get('percent'))} for s in node.findall('Subpopulations/Statistic')]


def populations(node, parent, out):
    for pop in node.findall('Subpopulations/Population'):
        path = (parent or '') + '/' + pop.get('name')
        g = pop.find('Gate')
        out.append({'path': path, 'parent': parent, 'count': int(pop.get('count')),
                    'gate': gate(g[0]) if g is not None and len(g) else None, 'statistics': statistics(pop)})
        populations(pop, path, out)
    for kind in ('NotNode', 'AndNode', 'OrNode'):
        for pop in node.findall('Subpopulations/' + kind):
            path = (parent or '') + '/' + pop.get('name')
            out.append({'path': path, 'parent': parent, 'count': int(pop.get('count')), 'gate': {'type': kind},
                        'statistics': statistics(pop)})


def load(wsp_path, resolve):
    root = etree.parse(wsp_path).getroot()
    rescale = {c.get('cyt'): float(c.get('linearRescale', 1)) for c in root.iter('Cytometer')}
    samples, missing = [], 0
    for s in root.findall('.//SampleList/Sample'):
        kw = {k.get('name'): k.get('value') for k in s.find('Keywords')}
        node = s.find('SampleNode')
        fcs = resolve(kw)
        if fcs is None:
            missing += 1
            continue
        pops = []
        populations(node, None, pops)
        samples.append({'name': node.get('name'), 'fcs': fcs, 'events': int(node.get('count')),
                        'rescale': rescale.get(kw.get('$CYT'), 1.0), 'scales': scales(s.find('Transformations')),
                        'populations': pops, 'statistics': statistics(node)})
    return samples, missing


def by_manifest(path):
    index = {}
    for r in csv.DictReader(open(path, newline='')):
        index.setdefault((r['plate_id'], r['well'], r['begin']), []).append(r['path'])
    def resolve(kw):
        found = index.get((kw.get('$PLATEID'), kw.get('$WELLID'), kw.get('$BEGINDATETIME')), [])
        return found[0] if len(found) == 1 else None
    return resolve


def by_folder(folder):
    def resolve(kw):
        path = os.path.join(folder, os.path.basename(kw.get('$FIL') or ''))
        # Some instruments leave the extension out of $FIL.
        return next((p for p in (path, path + '.fcs') if os.path.isfile(p)), None)
    return resolve


def main(argv):
    if len(argv) < 4 or (len(argv) - 1) % 4:
        sys.exit(__doc__)
    out = os.path.realpath(argv[0])
    if out == REPO or out.startswith(REPO + os.sep):
        sys.exit('The case file holds private lab data. Write it outside the repository.')
    sets = []
    for i in range(1, len(argv), 4):
        flag, wsp_path, where, source = argv[i:i + 4]
        if flag not in ('--wsp', '--look') or where not in ('--manifest', '--fcs-dir'):
            sys.exit(__doc__)
        samples, missing = load(wsp_path, by_manifest(source) if where == '--manifest' else by_folder(source))
        sets.append({'label': 'workspace %d' % (len(sets) + 1), 'look': flag == '--look', 'samples': samples})
        gates = sum(len(s['populations']) for s in samples)
        stats = sum(len(p['statistics']) for s in samples for p in s['populations']) + sum(len(s['statistics']) for s in samples)
        print('workspace %d: %d samples, %d populations, %d statistics, %d samples without an FCS file'
              % (len(sets), len(samples), gates, stats, missing))
    with open(out, 'w') as f:
        json.dump({'about': 'Private lab data. Never commit.', 'sets': sets}, f)


if __name__ == '__main__':
    main(sys.argv[1:])
