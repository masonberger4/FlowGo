//! Reads a small workspace written by hand in FlowJo's format, with every
//! kind of content the reader knows, and checks what comes out.
//!
//! Nothing in it is lab data: the names, numbers and events are made up.

#![allow(missing_docs, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Cursor;

use flowgo_comp::Unmixer;
use flowgo_fcs::FcsFile;
use flowgo_gate::{Columns, PopulationId, Scale};
use flowgo_table::{ColumnDefinition, CsvSink, SampleInput, StatisticKind, TableOptions, TableRun};
use flowgo_wsp::{
    Binder, Edit, FileIdentity, GateShape, Link, PopulationKind, Span, WspError, link, read, read_keywords,
    read_with, relink, rewrite, statistic_key,
};

/// The workspace, shared with the tests of saving.
const WORKSPACE: &str = include_str!("data/synthetic.xml");

/// Six events: FSC-A, SSC-A, FL1-A, FL2-A.
fn events() -> [Vec<f64>; 4] {
    [
        vec![100.0, 200.0, 300.0, 600.0, 800.0, 900.0],
        vec![100.0, 200.0, 300.0, 600.0, 800.0, 100.0],
        vec![50.0, 500.0, 500.0, 50.0, 0.0, 0.0],
        vec![0.0; 6],
    ]
}

fn workspace() -> flowgo_wsp::Workspace {
    read(WORKSPACE.as_bytes()).expect("the synthetic workspace reads")
}

fn slice(span: Span) -> &'static str {
    &WORKSPACE[span.start as usize..span.end as usize]
}

#[test]
fn samples_groups_and_settings_are_read() {
    let ws = workspace();
    assert_eq!(ws.flowjo_version(), Some("10.10.1"));
    assert_eq!(ws.source_len, WORKSPACE.len() as u64);
    assert!(ws.notes.is_empty(), "{:?}", ws.notes);

    assert_eq!(ws.samples.len(), 2);
    let first = &ws.samples[0];
    assert_eq!((first.id.as_str(), first.name.as_str()), ("1", "A01 Well.fcs"));
    assert_eq!(first.event_count, Some(6));
    assert_eq!(first.file_name().as_deref(), Some("A01 Well.fcs"));
    assert_eq!(first.keyword_count, 16);
    let identity = &first.identity;
    assert_eq!(identity.fil.as_deref(), Some("A01 Well.fcs"));
    assert_eq!(identity.events, Some(6));
    assert_eq!(identity.start_time.as_deref(), Some("10:00:00"));
    assert_eq!(identity.plate.as_deref(), Some("Plate_001"));
    assert_eq!(identity.well.as_deref(), Some("A01"));
    assert_eq!(ws.samples[1].identity.well.as_deref(), Some("A2"));

    // FlowJo lists a matrix's results after the file's own parameters.
    let names: Vec<&str> = first.parameters.iter().map(|p| &*p.name).collect();
    assert_eq!(
        names,
        ["FSC-A", "SSC-A", "FL1-A", "FL2-A", "Comp-FL1-A", "Comp-FL2-A"]
    );
    assert_eq!(first.file_parameters().len(), 4);
    assert_eq!(&*first.parameters[2].label, "CD3 & friends");
    assert_eq!(ws.parameter_names(first).len(), 6);
    assert_eq!(ws.samples[1].file_parameters().len(), 4);

    assert_eq!(first.transforms.len(), 6);
    assert_eq!(first.transform("FL1-A").unwrap().kind(), "biex");
    assert_eq!(first.transform("FL1-A").unwrap().number("pos"), Some(3.0));
    assert_eq!(first.transform("FL2-A").unwrap().kind(), "log");
    // Equal scales are one object.
    assert!(std::sync::Arc::ptr_eq(
        &first.transforms[0].transform,
        &ws.samples[1].transforms[1].transform
    ));

    assert_eq!(ws.cytometers.len(), 1);
    assert_eq!(ws.cytometer_of(first).unwrap().name, "Made up");
    assert_eq!(ws.rescale_of(first), 100.0);
    assert_eq!(ws.rescale_of(&ws.samples[1]), 1.0);
    assert_eq!(
        ws.cytometers[0].node.child("LinParams").unwrap().children[0].text,
        "time"
    );

    // The matrix is listed once and repeated on the sample: kept once.
    assert_eq!(ws.matrices.len(), 1);
    assert!(ws.matrices[0].listed);
    assert_eq!(ws.matrices[0].id.as_deref(), Some("m-1"));
    assert_eq!(first.matrix, Some(0));
    assert_eq!(
        ws.matrix_of(first).unwrap().output_names(),
        ["Comp-FL1-A", "Comp-FL2-A"]
    );
    assert_eq!(ws.samples[1].matrix, None);

    assert_eq!(ws.groups.len(), 2);
    assert_eq!(ws.groups[0].sample_ids, ["2", "1"]);
    let stained = &ws.groups[1];
    assert_eq!(stained.criteria[0].keyword, "$FIL");
    assert_eq!(stained.criteria[0].function, "Contains");
    assert_eq!(stained.manually_included, ["1"]);
    assert_eq!(stained.excluded, ["2"]);
    assert_eq!(stained.populations.len(), 1);
    assert!(
        stained
            .settings
            .iter()
            .any(|(k, v)| k == "foreground" && v == "#ff0000")
    );

    assert_eq!(ws.samples[1].other.len(), 1);
    assert_eq!(ws.samples[1].other[0].0, "Mystery");
    assert_eq!(
        slice(ws.samples[1].other[0].1),
        "<Mystery level=\"1\" ><Inside/></Mystery>"
    );
}

#[test]
fn the_gating_tree_is_read() {
    let ws = workspace();
    let sample = &ws.samples[0];
    let names: Vec<&str> = sample.populations.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Cells",
            "Low",
            "High",
            "Outside",
            "Not Low",
            "Low or High",
            "Low and High",
            "Round",
            "Stained",
            "Curly",
            "Below curly",
            "Odd axis"
        ]
    );
    assert_eq!(sample.populations[0].parent, None);
    assert!(sample.populations[1..10].iter().all(|p| p.parent == Some(0)));
    assert_eq!(sample.populations[10].parent, Some(9));
    assert_eq!(sample.path(10), ["Cells", "Curly", "Below curly"]);
    assert_eq!(sample.populations[1].count, Some(2));

    let PopulationKind::Gate(cells) = &sample.populations[0].kind else {
        panic!("Cells is a gate");
    };
    assert_eq!(cells.id.as_deref(), Some("ID1"));
    assert_eq!(cells.resolution, Some(256));
    assert!(matches!(&cells.shape, GateShape::Polygon { x, y, vertices }
        if x == "FSC-A" && y == "SSC-A" && vertices.len() == 4 && vertices[2] == [700.0, 700.0]));
    let PopulationKind::Gate(high) = &sample.populations[2].kind else {
        panic!("High is a gate");
    };
    assert_eq!(high.parent_id.as_deref(), Some("ID1"));
    assert!(matches!(&high.shape, GateShape::Rectangle { dimensions }
        if dimensions.len() == 1 && dimensions[0].min == Some(500.0) && dimensions[0].max.is_none()));
    let PopulationKind::Gate(outside) = &sample.populations[3].kind else {
        panic!("Outside is a gate");
    };
    assert!(!outside.events_inside);
    assert_eq!(
        sample.populations[4].kind,
        PopulationKind::Not(vec!["Cells/Low".into()])
    );
    assert!(matches!(&sample.populations[5].kind, PopulationKind::Or(names) if names.len() == 2));
    let PopulationKind::Gate(round) = &sample.populations[7].kind else {
        panic!("Round is a gate");
    };
    assert!(
        matches!(&round.shape, GateShape::Ellipse { distance, edge, .. } if *distance == 40.0 && edge.len() == 2)
    );
    let PopulationKind::Gate(curly) = &sample.populations[9].kind else {
        panic!("Curly is a gate");
    };
    assert_eq!(
        curly.shape,
        GateShape::Other {
            element: "CurlyQuad".into()
        }
    );

    // Statistics hang on the population they are listed under.
    assert_eq!(sample.statistics.len(), 1);
    assert_eq!(sample.populations[0].statistics.len(), 4);
    let median = &sample.populations[0].statistics[1];
    assert_eq!(
        (median.name.as_str(), median.parameter.as_str(), median.value),
        ("Median", "FSC-A", Some(250.0))
    );
    assert_eq!(sample.populations[0].statistics[2].percent, Some(50.0));
    assert_eq!(sample.populations[0].statistics[3].value, None);
    assert_eq!(sample.populations[1].statistics[1].ancestor, "Cells");
    assert_eq!(statistic_key("Freq. of Parent"), "freqofparent");
    assert_eq!(statistic_key("fj.stat.freqofparent"), "freqofparent");
}

#[test]
fn the_engine_reproduces_the_stored_counts_and_statistics() {
    let ws = workspace();
    let sample = &ws.samples[0];
    let names = ws.parameter_names(sample);
    let mut binder = Binder::new();
    let binding = binder.bind(sample, &names);

    // The CurlyQuad gate, its child and the gate on an unknown kind of axis
    // are left out, each with a reason. Everything else is bound.
    let bound: Vec<bool> = binding.population_ids.iter().map(Option::is_some).collect();
    assert_eq!(
        bound,
        [
            true, true, true, true, true, true, true, true, true, false, false, false
        ]
    );
    assert_eq!(binding.population_ids[1], Some(PopulationId(2)));
    assert!(
        binding
            .notes
            .iter()
            .any(|n| n.contains("Cells/Curly") && n.contains("CurlyQuad"))
    );
    assert!(
        binding
            .notes
            .iter()
            .any(|n| n.contains("Below curly") && n.contains("parent"))
    );
    assert!(
        binding
            .notes
            .iter()
            .any(|n| n.contains("Odd axis") && n.contains("miltenyi"))
    );
    assert!(binding.notes.iter().any(|n| n.contains("Wobble")));
    assert_eq!(binding.notes.len(), 4, "{:?}", binding.notes);
    // FSC-A, SSC-A and the first matrix result.
    assert_eq!(binding.parameters, [0, 1, 4]);

    // The matrix results come from the compensation crate.
    let [fsc, ssc, fl1, fl2] = events();
    let matrix = ws.matrix_of(sample).unwrap();
    let raw_names: Vec<&str> = sample.file_parameters().iter().map(|p| &*p.name).collect();
    let unmixer = Unmixer::new(matrix, &raw_names).unwrap();
    assert_eq!(unmixer.inputs(), [2, 3]);
    let results = unmixer.apply(&[&fl1, &fl2]).unwrap();
    let mut columns = Columns::new(vec![
        fsc,
        ssc,
        fl1.clone(),
        fl2.clone(),
        results[0].clone(),
        results[1].clone(),
    ])
    .unwrap();

    let evaluation = binding.tree.evaluate(&binding.scales, &mut columns).unwrap();
    for (node, id) in sample.populations.iter().zip(&binding.population_ids) {
        if let Some(id) = id {
            assert_eq!(evaluation.count(*id), node.count, "{}", node.name);
        }
    }

    let requests: Vec<_> = binding.statistics.iter().map(|s| s.request).collect();
    let values = evaluation
        .statistics(&binding.tree, &binding.scales, &mut columns, &requests)
        .unwrap();
    assert_eq!(values.len(), 7);
    for (bound, value) in binding.statistics.iter().zip(values) {
        let def = match bound.population {
            Some(p) => &sample.populations[p].statistics[bound.index],
            None => &sample.statistics[bound.index],
        };
        let (stored, value) = (def.value.unwrap(), value.unwrap());
        assert!(
            (value - stored).abs() <= 1e-9 * stored,
            "{}: {value} against {stored}",
            def.name
        );
    }

    // A sample with no gates binds to an empty tree.
    let empty = binder.bind(&ws.samples[1], &ws.parameter_names(&ws.samples[1]));
    assert!(empty.tree.is_empty() && empty.notes.is_empty());

    // Every kind of axis the gating engine knows becomes a scale.
    assert!(matches!(
        binder.scale(sample.transform("FSC-A").unwrap()),
        Ok(Scale::Linear { .. })
    ));
    assert!(binder.scale(sample.transform("FL1-A").unwrap()).is_ok());
    assert!(binder.scale(sample.transform("FL2-A").unwrap()).is_ok());
    assert!(binder.scale(sample.transform("Comp-FL2-A").unwrap()).is_err());
}

#[test]
fn tables_layouts_and_other_sections_are_kept() {
    let ws = workspace();
    let names: Vec<&str> = ws.sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "WindowPosition",
            "Matrices",
            "Cytometers",
            "Groups",
            "SampleList",
            "TableEditor",
            "LayoutEditor",
            "experiment"
        ]
    );
    assert_eq!(
        ws.section("WindowPosition")
            .unwrap()
            .node
            .as_ref()
            .unwrap()
            .attr("width"),
        Some("900")
    );
    assert!(ws.section("SampleList").unwrap().node.is_none());

    let tables = ws.tables();
    assert_eq!(tables.len(), 1);
    assert_eq!(
        (tables[0].name(), tables[0].group(), tables[0].iteration_type()),
        ("Table", "Stained", "SAMPLE")
    );
    let columns = tables[0].columns();
    assert_eq!(columns.len(), 2);
    assert_eq!(columns[0].analysis_path(), "Cells/Low");
    assert_eq!(columns[0].statistic(), "fj.stat.freqofparent");
    assert_eq!(columns[0].rename(), "Low cells");
    assert_eq!(
        (columns[1].parameter(), columns[1].parameter_label()),
        ("FL1-A", "CD3")
    );
    assert!(columns[1].hidden() && !columns[0].hidden());
    assert_eq!(columns[1].percentile(), Some(0.0));
    assert_eq!(
        tables[0].node().child("PageSection").unwrap().text,
        "<b>Header</b>"
    );

    let layouts = ws.layouts();
    assert_eq!(layouts.len(), 1);
    assert_eq!((layouts[0].name(), layouts[0].group()), ("Layout", "Stained"));
    let charts = layouts[0].charts();
    assert_eq!(charts.len(), 1);
    assert_eq!(charts[0].frame(), [77.0, 26.0, 300.0, 250.0]);
    assert_eq!(
        (charts[0].graph_type(), charts[0].axis("x")),
        ("Histogram", "FL1-A")
    );
    assert_eq!(charts[0].layers(), [("1", "Cells/Low"), ("2", "Cells")]);
    assert_eq!(charts[0].node().descendants("Content")[0].text, "kept <as is>");
}

#[test]
fn a_table_becomes_a_table_definition() {
    let ws = workspace();
    let table = ws.tables()[0];
    let import = table.definition();
    assert!(import.left_out.is_empty());
    assert_eq!(import.definition.name, "Table");
    assert_eq!(
        import.definition.columns,
        [
            ColumnDefinition::statistic("Cells/Low", StatisticKind::FreqOfParent).renamed("Low cells"),
            ColumnDefinition {
                hidden: true,
                ..ColumnDefinition::statistic_of("Cells", StatisticKind::Median, "FL1-A")
            },
        ]
    );
    // The hidden column is kept and not exported.
    assert_eq!(import.definition.headers(), ["Low cells"]);

    // The rows are the members of the table's group, in the group's order.
    let names = |ws: &flowgo_wsp::Workspace, table: &flowgo_wsp::Table<'_>| -> Vec<String> {
        ws.table_samples(table).iter().map(|s| s.name.clone()).collect()
    };
    assert_eq!(names(&ws, &table), ["A01 Well.fcs"]);
    assert_eq!(ws.group("Stained").unwrap().sample_ids, ["1"]);
    assert!(ws.group("Nobody").is_none());
    let all = read(
        WORKSPACE
            .replace(
                r#"iterationValue="1"  groupName="Stained""#,
                r#"iterationValue="1"  groupName="All Samples""#,
            )
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(names(&all, &all.tables()[0]), ["A02 Well.fcs", "A01 Well.fcs"]);
    // A group the workspace does not have: every sample, in file order.
    let lost = read(
        WORKSPACE
            .replace(
                r#"iterationValue="1"  groupName="Stained""#,
                r#"iterationValue="1"  groupName="Gone""#,
            )
            .as_bytes(),
    )
    .unwrap();
    assert_eq!(names(&lost, &lost.tables()[0]), ["A01 Well.fcs", "A02 Well.fcs"]);
}

/// The synthetic workspace with more columns in its table.
fn workspace_with_columns(columns: &str) -> flowgo_wsp::Workspace {
    let text = WORKSPACE.replace("    </Table>", &format!("{columns}    </Table>"));
    assert_ne!(text, WORKSPACE);
    read(text.as_bytes()).expect("the synthetic workspace reads")
}

#[test]
fn every_kind_of_table_column_is_read_or_left_out_with_a_reason() {
    let ws = workspace_with_columns(
        r#"      <TColumn analysisPath="Cells"  name="Count"  statistic="Count"  parameterName="FL1-A :: CD3"  rename=""  formula=""  valueType="statistic" />
      <TColumn analysisPath="Cells/Low"  name="Low"  statistic="fj.stat.freqof"  ancestor="Cells"  parameterName=""  valueType="statistic" />
      <TColumn analysisPath="Cells"  name="Percentile : FSC-A"  statistic="Percentile"  percentile="90"  parameterName="FSC-A"  valueType="statistic" />
      <TColumn analysisPath="Cells"  name="gm"  statistic="geometric mean"  parameterName="FSC-A"  valueType="statistic" />
      <TColumn analysisPath="Cells"  name="mad"  statistic="Median Abs Dev Percent"  parameterName="FSC-A"  valueType="statistic" />
      <TColumn analysisPath=""  name="$CYT"  statistic=""  parameterName=""  rename="Cytometer"  valueType="keyword" />
      <TColumn analysisPath=""  name="Shown"  keyword="$DATE"  valueType="Keyword" />
      <TColumn analysisPath="Cells"  name="Ratio"  statistic=""  formula="&lt;Low&gt; / 2"  rename="Half"  valueType="formula" />
      <TColumn analysisPath="Cells"  name="Wobble : FSC-A"  statistic="Wobble"  parameterName="FSC-A"  valueType="statistic" />
      <TColumn analysisPath="Cells"  name="No ancestor"  statistic="fj.stat.freqof"  ancestor=""  valueType="statistic" />
      <TColumn analysisPath="Cells"  name="No percentile"  statistic="percentile"  parameterName="FSC-A"  valueType="statistic" />
      <TColumn analysisPath="Cells"  name="Nothing"  valueType="statistic" />
"#,
    );
    let import = ws.tables()[0].definition();
    assert_eq!(
        import.definition.columns[2..],
        [
            // A count drops the parameter FlowJo still lists.
            ColumnDefinition::statistic("Cells", StatisticKind::Count),
            ColumnDefinition::statistic("Cells/Low", StatisticKind::FreqOf("Cells".into())),
            ColumnDefinition::statistic_of("Cells", StatisticKind::Percentile(90.0), "FSC-A"),
            // Names are read the way the binder reads them, whatever their spelling.
            ColumnDefinition::statistic_of("Cells", StatisticKind::GeometricMean, "FSC-A"),
            ColumnDefinition::statistic_of("Cells", StatisticKind::MedianAbsDevPercent, "FSC-A"),
            ColumnDefinition::keyword("$CYT").renamed("Cytometer"),
            ColumnDefinition::keyword("$DATE"),
            // A formula comes in as written, under its rename.
            ColumnDefinition::formula("<Low> / 2").renamed("Half"),
        ]
    );
    let left_out: Vec<(usize, &str, &str)> = import
        .left_out
        .iter()
        .map(|c| (c.index, c.name.as_str(), c.why.as_str()))
        .collect();
    assert_eq!(
        left_out,
        [
            (10, "Wobble : FSC-A", "FlowGo has no statistic \"Wobble\""),
            (
                11,
                "No ancestor",
                "it is a frequency of an ancestor it does not name"
            ),
            (12, "No percentile", "it gives no percentile"),
            (13, "Nothing", "it names no statistic"),
        ]
    );
}

#[test]
fn a_table_of_the_workspace_is_exported_from_the_events() {
    let ws = workspace_with_columns(
        r#"      <TColumn analysisPath="Cells"  name="Mean : FL1-A"  statistic="Mean"  parameterName="FL1-A :: CD3"  rename=""  formula=""  ishiddencolumn="0"  valueType="statistic" />
      <TColumn analysisPath="Cells"  name="Count"  statistic="Count"  parameterName=""  valueType="statistic" />
      <TColumn analysisPath="Cells/Low"  name="Low"  statistic="fj.stat.freqof"  ancestor="Cells"  valueType="statistic" />
      <TColumn analysisPath=""  name="$CYT"  valueType="keyword" />
      <TColumn analysisPath="Cells"  name="Mean : Nothing-A"  statistic="Mean"  parameterName="Nothing-A"  valueType="statistic" />
      <TColumn analysisPath="Cells/Nobody"  name="Nobody"  statistic="Count"  valueType="statistic" />
"#,
    );
    let table = ws.tables()[0];
    let import = table.definition();
    assert!(import.left_out.is_empty());
    let samples = ws.table_samples(&table);
    assert_eq!(samples.len(), 1);
    let sample = samples[0];
    let names = ws.parameter_names(sample);

    // No gate or statistic of the sample uses FL1-A. The table does, so
    // binding for the table makes its scale ready and lists it to load.
    let mut binder = Binder::new();
    let plain = binder.bind(sample, &names);
    assert_eq!(plain.parameters, [0, 1, 4]);
    assert!(plain.scales.get(2).is_none());
    let binding = binder.bind_for_table(sample, &names, &import.definition);
    assert_eq!(binding.parameters, [0, 1, 2, 4]);
    assert!(binding.scales.get(2).is_some());
    assert_eq!(binding.tree.len(), plain.tree.len());
    // The hidden column's parameter is the same FL1-A; a column on a
    // parameter the sample lacks is noted and its cell stays empty.
    let about_table: Vec<&String> = binding
        .notes
        .iter()
        .filter(|n| n.starts_with("table column"))
        .collect();
    assert_eq!(about_table.len(), 1, "{:?}", binding.notes);
    assert!(about_table[0].contains("Cells | Mean (Nothing-A)") && about_table[0].contains("Nothing-A"));
    assert_eq!(binding.notes.len(), plain.notes.len() + 1);

    let [fsc, ssc, fl1, fl2] = events();
    let matrix = ws.matrix_of(sample).unwrap();
    let raw_names: Vec<&str> = sample.file_parameters().iter().map(|p| &*p.name).collect();
    let results = Unmixer::new(matrix, &raw_names)
        .unwrap()
        .apply(&[&fl1, &fl2])
        .unwrap();
    let mut columns = Columns::new(vec![fsc, ssc, fl1, fl2, results[0].clone(), results[1].clone()]).unwrap();

    let keywords = |name: &str| (name == "$CYT").then(|| "SYNTH".to_owned());
    let mut run = TableRun::start(
        &import.definition,
        TableOptions::default(),
        CsvSink::new(Vec::new()),
    )
    .unwrap();
    run.add_sample(SampleInput {
        name: &sample.name,
        tree: &binding.tree,
        scales: &binding.scales,
        parameters: &names,
        keywords: &keywords,
        source: &mut columns,
    })
    .unwrap();
    let csv = String::from_utf8(run.finish().unwrap().into_inner()).unwrap();
    // Four of the six events are Cells, two of those are Low, and the Cells
    // have FL1-A values of 50, 500, 500 and 50.
    let expected = [
        ",Low cells,Cells | Mean (FL1-A),Cells | Count,Cells/Low | Freq. of Cells,$CYT,Cells | Mean (Nothing-A),Cells/Nobody | Count",
        "A01 Well.fcs,50.0 %,275,4,50.0 %,SYNTH,,",
        "Mean,50.0 %,275,4.00,50.0 %,,,",
        "SD,,,,,,,",
        "",
    ]
    .join("\r\n");
    assert_eq!(csv, expected);
}

#[test]
fn keywords_stay_in_the_file_and_are_read_on_request() {
    let ws = workspace();
    let mut source = Cursor::new(WORKSPACE.as_bytes());
    let mut seen = Vec::new();
    read_keywords(&mut source, &ws.samples[0], |name, value| {
        seen.push((name.to_owned(), value.to_owned()))
    })
    .unwrap();
    assert_eq!(seen.len(), ws.samples[0].keyword_count);
    assert_eq!(seen[0], ("$FIL".to_owned(), "A01 Well.fcs".to_owned()));
    assert_eq!(
        seen[15],
        (
            "NOTE".to_owned(),
            "a <long> value AB with > and 'quotes'".to_owned()
        )
    );

    // A source that is not the file the sample came from is refused.
    let mut other = Cursor::new(WORKSPACE.replace("<Keywords>", "<Keywordz>").into_bytes());
    assert!(matches!(
        read_keywords(&mut other, &ws.samples[0], |_, _| {}),
        Err(WspError::Span(_)) | Err(WspError::Xml { .. })
    ));
}

#[test]
fn every_span_is_the_element_it_names() {
    let ws = workspace();
    for sample in &ws.samples {
        assert!(slice(sample.span).starts_with("<Sample>") && slice(sample.span).ends_with("</Sample>"));
        let keywords = slice(sample.keywords_span.unwrap());
        assert!(keywords.starts_with("<Keywords>") && keywords.ends_with("</Keywords>"));
        for node in &sample.populations {
            let text = slice(node.span);
            assert!(text.starts_with('<') && text.contains(&format!("name=\"{}\"", node.name)));
            assert!(
                text.ends_with("</Population>") || text.ends_with("Node>"),
                "{text}"
            );
        }
    }
    for group in &ws.groups {
        assert!(slice(group.span).starts_with("<GroupNode") && slice(group.span).ends_with("</GroupNode>"));
    }
    assert!(slice(ws.matrices[0].span).starts_with("<transforms:spilloverMatrix"));
    assert!(slice(ws.matrices[0].span).ends_with("</transforms:spilloverMatrix>"));
    for section in &ws.sections {
        assert!(
            slice(section.span).starts_with(&format!("<{}", section.name)),
            "{}",
            section.name
        );
    }
    assert_eq!(slice(ws.section("experiment").unwrap().span), "<experiment/>");
}

#[test]
fn rewriting_keeps_every_byte_that_is_not_edited() {
    let ws = workspace();
    let mut source = Cursor::new(WORKSPACE.as_bytes());

    let mut same = Vec::new();
    rewrite(&mut source, ws.source_len, &[], &mut same).unwrap();
    assert_eq!(same, WORKSPACE.as_bytes());

    // Replace one population and drop the second sample's keywords.
    let low = ws.samples[0].populations[1].span;
    let keywords = ws.samples[1].keywords_span.unwrap();
    let edits = [
        Edit {
            span: keywords,
            replacement: b"<Keywords/>".to_vec(),
        },
        Edit {
            span: low,
            replacement: slice(low).replace("name=\"Low\"", "name=\"Lower\"").into_bytes(),
        },
    ];
    let mut edited = Vec::new();
    rewrite(&mut source, ws.source_len, &edits, &mut edited).unwrap();
    let expected = format!(
        "{}{}{}<Keywords/>{}",
        &WORKSPACE[..low.start as usize],
        slice(low).replace("name=\"Low\"", "name=\"Lower\""),
        &WORKSPACE[low.end as usize..keywords.start as usize],
        &WORKSPACE[keywords.end as usize..]
    );
    assert_eq!(String::from_utf8(edited.clone()).unwrap(), expected);
    let again = read(edited.as_slice()).unwrap();
    assert_eq!(again.samples[0].populations[1].name, "Lower");
    assert_eq!(again.samples[1].keyword_count, 0);
    assert_eq!(
        again.samples[0].populations.len(),
        ws.samples[0].populations.len()
    );

    let overlapping = [edits[1].clone(), edits[1].clone()];
    assert!(matches!(
        rewrite(&mut source, ws.source_len, &overlapping, &mut Vec::new()),
        Err(WspError::Span(_))
    ));
    let past_the_end = [Edit {
        span: Span {
            start: ws.source_len,
            end: ws.source_len + 1,
        },
        replacement: Vec::new(),
    }];
    assert!(rewrite(&mut source, ws.source_len, &past_the_end, &mut Vec::new()).is_err());
}

#[test]
fn samples_are_matched_to_files_by_what_is_in_them() {
    let ws = workspace();
    let on_disk = |name: &str, fil: &str, events: u64, well: &str| FileIdentity {
        file_name: Some(name.into()),
        fil: Some(fil.into()),
        events: Some(events),
        well: Some(well.into()),
        ..FileIdentity::default()
    };
    let files = [
        // Same names as the workspace's files, but another plate's data.
        on_disk("A01 Well.fcs", "A01 Well.fcs", 9000, "A01"),
        on_disk("A02 Well.fcs", "A02 Well.fcs", 9000, "A02"),
        // The right data under other names.
        on_disk("renamed-b", "A02 Well.fcs", 6, "A02"),
        on_disk("renamed-a", "A01 Well.fcs", 6, "A1"),
    ];
    assert_eq!(
        relink(&ws.samples, &files),
        [
            Link::Found {
                file: 3,
                copies: vec![]
            },
            Link::Found {
                file: 2,
                copies: vec![]
            }
        ]
    );
    assert_eq!(relink(&ws.samples, &files[..2]), [Link::Missing, Link::Missing]);

    // A real FCS file is found by its own identity, whatever it is called.
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../flowgo-fcs/tests/data/public/fortessa_fcs3.0_float_be.fcs"
    );
    let file = FcsFile::open(path).unwrap();
    let identity = FileIdentity::of_fcs(&file, Some("fortessa_fcs3.0_float_be.fcs")).unwrap();
    assert_eq!(identity.events, Some(file.event_count()));
    let mut renamed = identity.clone();
    renamed.file_name = Some("something else".into());
    if identity.fil.is_some() {
        assert_eq!(
            link(&identity, &[files[0].clone(), renamed]),
            Link::Found {
                file: 1,
                copies: vec![]
            }
        );
    }
}

#[test]
fn files_that_are_not_workspaces_are_refused() {
    assert!(matches!(read(&b""[..]), Err(WspError::NotAWorkspace(_))));
    assert!(matches!(
        read(&b"FCS3.1    "[..]),
        Err(WspError::NotAWorkspace(_))
    ));
    assert!(matches!(
        read(&b"<html><body/></html>"[..]),
        Err(WspError::NotAWorkspace(_))
    ));
    assert!(matches!(
        read(&b"<Workspace><SampleList>"[..]),
        Err(WspError::Xml { .. })
    ));
    let utf16 = [0xFFu8, 0xFE, b'<', 0, b'W', 0];
    assert!(matches!(read(&utf16[..]), Err(WspError::Unsupported(_))));
    let limits = flowgo_wsp::ReadOptions {
        max_token_bytes: 1024,
        max_notes: 0,
    };
    let long = format!("<Workspace note=\"{}\"/>", "x".repeat(1 << 20));
    assert!(matches!(
        read_with(long.as_bytes(), &limits),
        Err(WspError::Unsupported(_))
    ));
    // A workspace with nothing in it is still a workspace.
    let empty = read(&b"<Workspace version=\"20.0\"/>"[..]).unwrap();
    assert!(empty.samples.is_empty() && empty.sections.is_empty());
}

#[test]
fn damaged_workspaces_never_panic() {
    // Cut anywhere, the file is an error, not a crash and not a half result.
    let bytes = WORKSPACE.as_bytes();
    let end = WORKSPACE.rfind("</Workspace>").unwrap();
    for cut in (0..end).step_by(7) {
        assert!(read(&bytes[..cut]).is_err(), "cut at {cut}");
    }
    // Bytes changed at random give an error or a workspace, never a panic.
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..2000 {
        let mut damaged = bytes.to_vec();
        for _ in 0..1 + next() % 4 {
            let at = (next() % damaged.len() as u64) as usize;
            match next() % 3 {
                0 => damaged[at] = (next() % 256) as u8,
                1 => {
                    damaged.remove(at);
                }
                _ => damaged.insert(at, b"<>\"/&= "[(next() % 7) as usize]),
            }
        }
        if let Ok(ws) = read(damaged.as_slice()) {
            let mut binder = Binder::new();
            for sample in &ws.samples {
                let _ = binder.bind(sample, &ws.parameter_names(sample));
                let _ = sample.file_name();
                for i in 0..sample.populations.len() {
                    let _ = sample.path(i);
                }
            }
            let _ = (ws.tables(), ws.layouts());
        }
    }
}
