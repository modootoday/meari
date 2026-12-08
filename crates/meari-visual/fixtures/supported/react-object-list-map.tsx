"use client";
import { useState } from "react";
type Props = {};
export function Fixture(props: Props) {
  const [items, setItems] = useState([
    { id: "layer-1", label: "Header", count: 3, active: true },
    { id: "layer-2", label: "Content", count: 5, active: false },
    { id: "layer-3", label: "Footer", count: 2, active: false },
  ]);
  const [selected, setSelected] = useState("layer-1");
  return (
    <div className="space-y-2 p-4">
      <div className="space-y-1.5">
        {items.map(item => (
          <div
            key={item.id}
            className={
              selected === item.id
                ? "flex items-center justify-between rounded-lg border border-blue-600 bg-blue-50 px-3 py-2 text-sm font-medium text-blue-900"
                : "flex items-center justify-between rounded-lg border border-zinc-200 bg-white px-3 py-2 text-sm text-zinc-700"
            }
            onClick={() => setSelected(item.id)}
          >
            <span>{item.label}</span>
            <span className="text-xs text-zinc-500">{item.count}</span>
          </div>
        ))}
      </div>
    </div>
  );
}
