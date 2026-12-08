"use client";
import { useCallback, useEffect, useMemo, useState } from "react";
type Props = {};
function useSyncedCounter(initial: number) {
  const [count, setCount] = useState(initial);
  const [status, setStatus] = useState("idle");
  useEffect(() => {
    setStatus("synced");
    return () => {
      setStatus("cleaned");
    };
  }, [count]);
  const label = useMemo(() => `Count: ${count}`, [count]);
  const increment = useCallback(() => setCount(c => c + 1), []);
  return { count, status, label, increment };
}
export function Fixture(props: Props) {
  const { count, status, label, increment } = useSyncedCounter(2);
  const [ready, setReady] = useState("booting");
  useEffect(() => {
    setReady("mounted");
    return () => {};
  }, [status]);
  return (
    <div className="space-y-3 p-4">
      <div className="flex items-center justify-between rounded-lg border border-zinc-200 bg-white px-3 py-2">
        <span className="text-sm font-semibold text-zinc-900">{label}</span>
        <span className="rounded bg-emerald-100 px-2 py-0.5 text-xs font-medium text-emerald-800">
          {status}
        </span>
      </div>
      <div className="flex items-center justify-between rounded-lg border border-zinc-200 bg-zinc-50 px-3 py-2">
        <span className="text-xs text-zinc-600">Lifecycle: {ready}</span>
        <button
          className="rounded bg-blue-600 px-3 py-1 text-xs font-medium text-white"
          onClick={increment}
        >
          Add ({count})
        </button>
      </div>
    </div>
  );
}
