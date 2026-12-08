"use client";
import { createContext, useContext } from "react";
type Props = {};
const ToneContext = createContext("neutral");
function ToneBadge() {
  const tone = useContext(ToneContext);
  return (
    <span className="inline-block rounded bg-zinc-100 px-2.5 py-1 text-xs font-medium text-zinc-800">
      Tone: {tone}
    </span>
  );
}
export function Fixture(props: Props) {
  return (
    <div className="space-y-3 p-4">
      <div className="rounded-lg border border-zinc-200 bg-white p-3">
        <ToneBadge />
      </div>
      <ToneContext.Provider value="accent">
        <div className="rounded-lg border border-blue-200 bg-blue-50 p-3">
          <ToneBadge />
          <ToneContext.Provider value="elevated">
            <div className="mt-2 rounded border border-emerald-200 bg-emerald-50 p-2">
              <ToneBadge />
            </div>
          </ToneContext.Provider>
        </div>
      </ToneContext.Provider>
    </div>
  );
}
