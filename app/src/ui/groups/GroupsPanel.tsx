import { type FormEvent, useEffect, useState } from "react";
import { type Criterion, describeRules, type GroupRow, groupStore, type KeywordRow, TESTS, type Test, useGroupState } from "../../state/groups";
import { useAppState, useStore } from "../../state/store";
import { type PopupItem, PopupMenu } from "../PopupMenu";
import "../../styles/groups.css";

/** The form under the list: a new group, or a new name for one. */
export type GroupsForm = { mode: "create"; withSelected: boolean } | { mode: "rename"; group: GroupRow };

/**
 * The workspace's groups, above the sample list. A click on a group narrows
 * the sample list to it; its menu puts samples in, takes them out, and
 * applies the gates of the sample in focus to the whole group. The sample
 * list holds the form, since a sample's own menu opens it too.
 */
export function GroupsPanel({ form, setForm }: { form: GroupsForm | null; setForm: (form: GroupsForm | null) => void }) {
  const main = useStore();
  const store = groupStore(main);
  const { groups, active } = useGroupState(store);
  const { samples, selected, focus, tree } = useAppState();
  const [menu, setMenu] = useState<{ group: GroupRow; x: number; y: number } | null>(null);

  const items = (group: GroupRow): PopupItem[] => [
    {
      label: "Apply the gates of the sample in focus",
      hint: group.members.length === 0 ? "The group is empty" : undefined,
      disabled: focus === null || (tree?.populations.length ?? 0) === 0 || group.members.length === 0,
      run: () => void store.applyFocus(group),
    },
    {
      label: "Add the selected samples",
      divided: true,
      disabled: selected.size === 0,
      run: () => void store.addSelected(group),
    },
    {
      label: "Take out the selected samples",
      disabled: selected.size === 0,
      run: () => void store.removeSelected(group),
    },
    {
      label: group.synchronized ? "Stop synchronizing gates" : "Synchronize gates",
      divided: true,
      run: () => void store.synchronize(group, !group.synchronized),
    },
    { label: "Rename", run: () => setForm({ mode: "rename", group }) },
    { label: "Remove the group", danger: true, run: () => void store.remove(group.id) },
  ];

  return (
    <div className="groups">
      <div className="groups-head">
        <h3>Groups</h3>
        <button type="button" className="link" onClick={() => setForm(form?.mode === "create" ? null : { mode: "create", withSelected: false })}>
          New group
        </button>
      </div>
      <div className="groups-list" role="listbox" aria-label="Groups">
        <button type="button" role="option" aria-selected={active === null} className="group-row" onClick={() => store.show(null)}>
          <span className="group-dot all" />
          <span className="clip">All Samples</span>
          <span className="group-count tabular">{samples.length.toLocaleString("en-US")}</span>
        </button>
        {groups.map((group) => (
          <button
            key={group.id}
            type="button"
            role="option"
            aria-selected={active === group.id}
            className="group-row"
            title={[
              group.criteria.length > 0 ? `${group.live ? "Live group" : "Group"}: ${describeRules(group.criteria)}` : "",
              group.gates > 0 ? `Holds ${group.gates === 1 ? "1 gate" : `${group.gates} gates`}` : "",
              group.synchronized ? "Gates are synchronized: a gate changed on one member changes on all" : "",
              "Right-click for more",
            ]
              .filter((line) => line !== "")
              .join("\n")}
            onClick={() => store.show(group.id)}
            onContextMenu={(event) => {
              event.preventDefault();
              setMenu({ group, x: event.clientX, y: event.clientY });
            }}
          >
            <span className="group-dot" style={group.colour === null ? undefined : { background: group.colour }} />
            <span className="clip">{group.name}</span>
            {group.synchronized && <span className="group-gates">sync</span>}
            {group.gates > 0 && <span className="group-gates">gates</span>}
            <span className="group-count tabular">{group.members.length.toLocaleString("en-US")}</span>
          </button>
        ))}
      </div>
      {form?.mode === "create" && <CreateForm key={String(form.withSelected)} startWithSelected={form.withSelected} onDone={() => setForm(null)} />}
      {form?.mode === "rename" && <RenameForm key={form.group.id} group={form.group} onDone={() => setForm(null)} />}
      {menu !== null && <PopupMenu x={menu.x} y={menu.y} label={`Group ${menu.group.name}`} items={items(menu.group)} onClose={() => setMenu(null)} />}
    </div>
  );
}

function CreateForm({ startWithSelected, onDone }: { startWithSelected: boolean; onDone: () => void }) {
  const main = useStore();
  const store = groupStore(main);
  const { selected } = useAppState();
  const [keywords, setKeywords] = useState<KeywordRow[]>([]);
  const [name, setName] = useState("");
  const [keyword, setKeyword] = useState("NAME");
  const [test, setTest] = useState<Test>("contains");
  const [value, setValue] = useState("");
  const [live, setLive] = useState(true);
  const [withSelected, setWithSelected] = useState(startWithSelected);

  useEffect(() => {
    let wanted = true;
    void store.keywords().then((rows) => {
      if (wanted) setKeywords(rows);
    });
    return () => {
      wanted = false;
    };
  }, [store]);

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    const criteria: Criterion[] = value.trim() === "" ? [] : [{ keyword, test, value: value.trim() }];
    if (await store.create(name, criteria, live, withSelected ? [...selected] : [])) onDone();
  };

  return (
    <form className="group-form" aria-label="New group" onSubmit={(event) => void submit(event)}>
      <input autoFocus aria-label="Group name" placeholder="Group name" value={name} onChange={(event) => setName(event.target.value)} />
      <div className="group-rule">
        <select aria-label="Keyword" value={keyword} onChange={(event) => setKeyword(event.target.value)}>
          {(keywords.length === 0 ? [{ keyword: "NAME", values: 0 }] : keywords).map((row) => (
            <option key={row.keyword} value={row.keyword}>
              {row.keyword === "NAME" ? "File name" : row.keyword}
            </option>
          ))}
        </select>
        <select aria-label="Comparison" value={test} onChange={(event) => setTest(event.target.value as Test)}>
          {TESTS.map((entry) => (
            <option key={entry.test} value={entry.test}>
              {entry.label}
            </option>
          ))}
        </select>
        <input aria-label="Text to match" placeholder="text (optional)" value={value} onChange={(event) => setValue(event.target.value)} />
      </div>
      <label className="group-check">
        <input type="checkbox" checked={live} onChange={(event) => setLive(event.target.checked)} />
        Live group: samples added later join it when they fit
      </label>
      {selected.size > 0 && (
        <label className="group-check">
          <input type="checkbox" checked={withSelected} onChange={(event) => setWithSelected(event.target.checked)} />
          Put the selected samples in it
        </label>
      )}
      <div className="group-actions">
        <button type="submit" className="button primary" disabled={name.trim() === ""}>
          Create group
        </button>
        <button type="button" className="button quiet" onClick={onDone}>
          Cancel
        </button>
        <button
          type="button"
          className="link"
          title="Makes one live group for each value the samples have for the keyword chosen above"
          onClick={() => void store.byKeyword(keyword).then((made) => made && onDone())}
        >
          One group per value
        </button>
      </div>
    </form>
  );
}

function RenameForm({ group, onDone }: { group: GroupRow; onDone: () => void }) {
  const store = groupStore(useStore());
  const [name, setName] = useState(group.name);
  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (name.trim() === group.name || (await store.rename(group.id, name))) onDone();
  };
  return (
    <form className="group-form" aria-label="Rename group" onSubmit={(event) => void submit(event)}>
      <input autoFocus aria-label="Group name" value={name} onChange={(event) => setName(event.target.value)} onFocus={(event) => event.target.select()} />
      <div className="group-actions">
        <button type="submit" className="button primary" disabled={name.trim() === ""}>
          Rename
        </button>
        <button type="button" className="button quiet" onClick={onDone}>
          Cancel
        </button>
      </div>
    </form>
  );
}
