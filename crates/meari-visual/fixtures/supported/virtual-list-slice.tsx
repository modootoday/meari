"use client";
import { useState } from "react";
type Props = {};
export function Fixture(props: Props) {
  const [rows, setRows] = useState([
    { id: "r40", pos: "41", title: "Row 0041", tag: "pinned" },
    { id: "r41", pos: "42", title: "Row 0042", tag: "active" },
    { id: "r42", pos: "43", title: "Row 0043", tag: "ready" },
    { id: "r43", pos: "44", title: "Row 0044", tag: "queued" },
  ]);
  const [selected, setSelected] = useState("r41");
  return (
    <div className="p-4">
      <div className="mb-2 flex items-center justify-between text-xs text-zinc-600">
        <span className="font-semibold text-zinc-900">Virtual Window Slice</span>
        <span>20000 rows · slice 41..44</span>
      </div>
      <div
        role="listbox"
        aria-label="Virtualized rows"
        className="h-56 overflow-hidden rounded-lg border border-zinc-300 bg-white"
      >
        <div
          data-virtual-spacer="top"
          className="h-8 border-b border-dashed border-zinc-200 bg-zinc-50 px-3 pt-2 text-xs text-zinc-400"
        >
          Spacer top (offset 1280px)
        </div>
        <div>
          {rows.map(row => (
            <div
              key={row.id}
              role="option"
              aria-setsize="20000"
              aria-posinset={row.pos}
              className={
                selected === row.id
                  ? "flex h-9 items-center justify-between border-b border-blue-200 bg-blue-50 px-3 text-xs font-semibold text-blue-900"
                  : "flex h-9 items-center justify-between border-b border-zinc-100 bg-white px-3 text-xs text-zinc-700"
              }
              onClick={() => setSelected(row.id)}
            >
              <span>{row.title}</span>
              <span className="rounded bg-zinc-100 px-1.5 py-0.5 text-xs text-zinc-600">
                {row.tag}
              </span>
            </div>
          ))}
        </div>
        <div
          data-virtual-spacer="bottom"
          className="h-12 bg-zinc-50 px-3 pt-3 text-xs text-zinc-400"
        >
          Spacer bottom (remaining 19956 rows)
        </div>
      </div>
    </div>
  );
}
