"use client";
import { useState } from "react";
type Props = {};
export function Fixture(props: Props) {
  const [mode, setMode] = useState("grid");
  const [level, setLevel] = useState("60");
  const [swatch, setSwatch] = useState("#2563eb");
  return (
    <div className="space-y-2.5 p-4 text-sm text-zinc-800">
      <div className="flex items-center justify-between gap-3">
        <label className="w-20 font-medium">Mode</label>
        <select className="w-48 rounded border border-zinc-300 bg-white px-2 py-1" value={mode} onChange={e => setMode(e.target.value)}>
          <option value="grid">Grid</option>
          <option value="list">List</option>
        </select>
      </div>
      <div className="flex items-center justify-between gap-3">
        <label className="w-20 font-medium">Level</label>
        <input type="range" min="0" max="100" className="w-48" value={level} onChange={e => setLevel(e.target.value)} />
      </div>
      <div className="flex items-center justify-between gap-3">
        <label className="w-20 font-medium">Color</label>
        <input type="color" className="h-8 w-16 rounded border border-zinc-300 bg-white p-0.5" value={swatch} onChange={e => setSwatch(e.target.value)} />
      </div>
    </div>
  );
}
