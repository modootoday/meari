"use client";
import { useReducer } from "react";
type Props = {};
function stepReducer(state: number, action: { type: string; by?: number }) {
  switch (action.type) {
    case "add": {
      return state + action.by;
    }
    case "sub": {
      return state - action.by;
    }
    default: {
      return state;
    }
  }
}
function selectReducer(state: string, action: { type: string; id?: string }) {
  switch (action.type) {
    case "select": {
      return action.id;
    }
    default: {
      return state;
    }
  }
}
export function Fixture(props: Props) {
  const [count, dispatchStep] = useReducer(stepReducer, 10);
  const [selected, dispatchSelect] = useReducer(selectReducer, "item-1");
  return (
    <div className="space-y-3 p-4">
      <div className="flex items-center gap-2">
        <button className="rounded bg-zinc-200 px-3 py-1 text-sm" onClick={() => dispatchStep({ type: "sub", by: 5 })}>-5</button>
        <span className="text-sm font-semibold text-zinc-900">Step {count}</span>
        <button className="rounded bg-blue-600 px-3 py-1 text-sm text-white" onClick={() => dispatchStep({ type: "add", by: 5 })}>+5</button>
      </div>
      <div className="flex items-center gap-2">
        <button className="rounded border border-zinc-300 bg-white px-3 py-1 text-sm text-zinc-800" onClick={() => dispatchSelect({ type: "select", id: "item-1" })}>Item 1</button>
        <button className="rounded border border-zinc-300 bg-white px-3 py-1 text-sm text-zinc-800" onClick={() => dispatchSelect({ type: "select", id: "item-2" })}>Item 2</button>
        <span className="text-sm text-zinc-600">Selected: {selected}</span>
      </div>
    </div>
  );
}
