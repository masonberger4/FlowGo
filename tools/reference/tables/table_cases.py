"""Turn FlowJo table exports into a case file for the private table check.

FlowJo's Table Editor exports a table to Excel: one row per sample of a group, one
column per statistic, then a Mean and an SD row. This script pairs such an export
(.xls or .xlsx) with the table's definition in the workspace it came from, and with
the gates, axis scales and FCS file of every sample of the table's group, in the
group's order. The Rust test crates/flowgo-table/tests/private_exports.rs then builds
the same table from the FCS files and compares it with FlowJo's export, cell by cell.

    python3 -I tools/reference/tables/table_cases.py OUT.json \\
        --table "Plate 1.wsp" "Table name" export.xls --manifest manifest.csv \\
        --table 30-Jul-2026.wsp "Table name" export.xls --fcs-dir /path/to/unpacked/fcs

Each --table is followed by the workspace, the table's name in it, the exported file,
and where the FCS files are, as for tools/reference/gating/wsp_cases.py.

The case file holds private lab data. It is refused inside the repository.
Needs lxml, and xlrd for .xls or openpyxl for .xlsx.
"""
import json, os, sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, '..', 'gating'))  # python3 -I leaves this folder off the path
import wsp_cases
from lxml import etree


def cells(path):
    """The first sheet as rows of {"n": number} or {"s": text}."""
    if path.lower().endswith('.xls'):
        import xlrd
        sheet = xlrd.open_workbook(path).sheets()[0]
        return [[{'n': c.value} if c.ctype == xlrd.XL_CELL_NUMBER else {'s': str(c.value)}
                 for c in sheet.row(r)] for r in range(sheet.nrows)]
    import openpyxl
    sheet = openpyxl.load_workbook(path, read_only=True).worksheets[0]
    return [[{'n': float(v)} if isinstance(v, (int, float)) else {'s': '' if v is None else str(v)}
             for v in row] for row in sheet.iter_rows(values_only=True)]


def column(node):
    a = node.attrib
    return {'path': a.get('analysisPath', ''), 'statistic': a.get('statistic', ''),
            'parameter': a.get('parameterName', '').split(' :: ')[0] or None,
            'ancestor': a.get('ancestor') or None,
            'percent': float(a['percentile']) if a.get('percentile') else None,
            'rename': a.get('rename') or None, 'hidden': a.get('ishiddencolumn') == '1',
            'value_type': a.get('valueType', ''), 'keyword': a.get('keyword') or None}


def load(wsp_path, table_name, resolve):
    root = etree.parse(wsp_path).getroot()
    rescale = {c.get('cyt'): float(c.get('linearRescale', 1)) for c in root.iter('Cytometer')}
    tables = [t for t in root.findall('.//TableEditor/Table') if t.get('name') == table_name]
    if len(tables) != 1:
        sys.exit('%d tables named %r in %s' % (len(tables), table_name, wsp_path))
    group = tables[0].find('Iteration').get('groupName')
    groups = [g for g in root.findall('.//Groups/GroupNode') if g.get('name') == group]
    if len(groups) != 1:
        sys.exit('%d groups named %r in %s' % (len(groups), group, wsp_path))
    by_id = {s.find('SampleNode').get('sampleID'): s for s in root.findall('.//SampleList/Sample')}
    samples, missing = [], 0
    # FlowJo lists a group's samples in the order of its SampleRefs, not of the SampleList.
    for ref in groups[0].findall('.//SampleRefs/SampleRef'):
        s = by_id[ref.get('sampleID')]
        kw = {k.get('name'): k.get('value') for k in s.find('Keywords')}
        node = s.find('SampleNode')
        fcs = resolve(kw)
        missing += fcs is None
        pops = []
        wsp_cases.populations(node, None, pops)
        samples.append({'name': node.get('name'), 'fcs': fcs, 'events': int(node.get('count')),
                        'rescale': rescale.get(kw.get('$CYT'), 1.0),
                        'scales': wsp_cases.scales(s.find('Transformations')), 'populations': pops})
    return {'columns': [column(c) for c in tables[0].findall('TColumn')], 'samples': samples}, missing


def main(argv):
    if len(argv) < 7 or (len(argv) - 1) % 6:
        sys.exit(__doc__)
    out = os.path.realpath(argv[0])
    if out == wsp_cases.REPO or out.startswith(wsp_cases.REPO + os.sep):
        sys.exit('The case file holds private lab data. Write it outside the repository.')
    tables = []
    for i in range(1, len(argv), 6):
        flag, wsp_path, name, export, where, source = argv[i:i + 6]
        if flag != '--table' or where not in ('--manifest', '--fcs-dir'):
            sys.exit(__doc__)
        resolve = wsp_cases.by_manifest(source) if where == '--manifest' else wsp_cases.by_folder(source)
        table, missing = load(wsp_path, name, resolve)
        table.update(label='table %d' % (len(tables) + 1), expected=cells(export))
        tables.append(table)
        print('table %d: %d columns, %d samples, %d samples without an FCS file, %d exported rows'
              % (len(tables), len(table['columns']), len(table['samples']), missing, len(table['expected'])))
    with open(out, 'w') as f:
        json.dump({'about': 'Private lab data. Never commit.', 'tables': tables}, f)


if __name__ == '__main__':
    main(sys.argv[1:])
