"use client";
import { useState } from "react";
type Props = {};
export function Fixture(props: Props) {
  const [note, setNote] = useState("Ready");
  const [size, setSize] = useState("42");
  return (
    <div className="space-y-2.5 p-4 text-sm text-zinc-800">
      <div className="flex items-start justify-between gap-3">
        <label className="w-20 pt-1 font-medium">Note</label>
        <textarea className="h-14 w-48 resize-none rounded border border-zinc-300 bg-white px-2 py-1" value={note} onChange={e => setNote(e.target.value)} />
      </div>
      <div className="flex items-center justify-between gap-3">
        <label className="w-20 font-medium">Size</label>
        <input type="number" className="w-48 rounded border border-zinc-300 bg-white px-2 py-1" value={size} onChange={e => setSize(e.target.value)} />
      </div>
    </div>
  );
}
