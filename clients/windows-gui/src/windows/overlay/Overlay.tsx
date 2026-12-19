import { useEffect, useState } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import type { OverlayDelta } from "../../ipc/types";

const NAMED_COLORS: Record<string, string> = {
  red: "#ef4444",
  orange: "#f97316",
  yellow: "#eab308",
  green: "#22c55e",
  mint: "#34d399",
  teal: "#14b8a6",
  cyan: "#06b6d4",
  blue: "#3b82f6",
  indigo: "#6366f1",
  purple: "#a855f7",
  pink: "#ec4899",
  brown: "#a16207",
  gray: "#71717a",
  white: "#ffffff",
  black: "#18181b",
};

function resolveColor(c: string | null): string {
  if (!c) return "#ff6b35";
  return NAMED_COLORS[c.toLowerCase()] ?? c;
}

function toLogical(pt: [number, number], origin: [number, number], scale: number): [number, number] {
  const s = scale > 0 ? scale : 1;
  return [(pt[0] - origin[0]) / s, (pt[1] - origin[1]) / s];
}

function toLogicalRect(
  r: [number, number, number, number],
  origin: [number, number],
  scale: number
): [number, number, number, number] {
  const s = scale > 0 ? scale : 1;
  return [(r[0] - origin[0]) / s, (r[1] - origin[1]) / s, r[2] / s, r[3] / s];
}

function catmullRomPath(pts: [number, number][]): string {
  if (pts.length < 2) return "";
  let d = `M ${pts[0][0]} ${pts[0][1]}`;
  for (let i = 0; i < pts.length - 1; i++) {
    const p0 = pts[Math.max(0, i - 1)];
    const p1 = pts[i];
    const p2 = pts[i + 1];
    const p3 = pts[Math.min(pts.length - 1, i + 2)];
    const c1x = p1[0] + (p2[0] - p0[0]) / 6;
    const c1y = p1[1] + (p2[1] - p0[1]) / 6;
    const c2x = p2[0] - (p3[0] - p1[0]) / 6;
    const c2y = p2[1] - (p3[1] - p1[1]) / 6;
    d += ` C ${c1x} ${c1y}, ${c2x} ${c2y}, ${p2[0]} ${p2[1]}`;
  }
  return d;
}

function arrowArc(a: [number, number], b: [number, number], straight: boolean): { path: string; angle: number } {
  if (straight) {
    return {
      path: `M ${a[0]} ${a[1]} L ${b[0]} ${b[1]}`,
      angle: Math.atan2(b[1] - a[1], b[0] - a[0]),
    };
  }
  const dx = b[0] - a[0];
  const dy = b[1] - a[1];
  const d = Math.hypot(dx, dy);
  if (d <= 1) {
    return { path: `M ${a[0]} ${a[1]} L ${b[0]} ${b[1]}`, angle: 0 };
  }
  let nx = -dy / d;
  let ny = dx / d;
  if (ny > 0 || (ny === 0 && nx > 0)) {
    nx = -nx;
    ny = -ny;
  }
  const bend = Math.min(d * 0.2, 80);
  const cx = (a[0] + b[0]) / 2 + nx * bend;
  const cy = (a[1] + b[1]) / 2 + ny * bend;
  return {
    path: `M ${a[0]} ${a[1]} Q ${cx} ${cy} ${b[0]} ${b[1]}`,
    angle: Math.atan2(b[1] - cy, b[0] - cx),
  };
}

interface DrawItem {
  id: string;
  shape: string;
  rect: [number, number, number, number] | null;
  points: [number, number][];
  anchor: [number, number] | null;
  step: number | null;
  text: string | null;
  color: string;
  keep: boolean;
  width: number;
  straight: boolean;
  expiresAt: number | null;
}

interface CompanionState {
  visible: boolean;
  status: string;
  x: number;
  y: number;
}

export function Overlay() {
  const [companion, setCompanion] = useState<CompanionState>({
    visible: false,
    status: "Idle",
    x: 40,
    y: 40,
  });
  const [items, setItems] = useState<DrawItem[]>([]);

  useEffect(() => {
    const channel = new Channel<OverlayDelta>();
    channel.onmessage = (delta) => {
      switch (delta.type) {
        case "companion": {
          setCompanion((prev) => {
            if (delta.x !== null && delta.y !== null) {
              const [lx, ly] = toLogical([delta.x, delta.y], delta.monitorOrigin, delta.scale);
              return { visible: delta.visible, status: delta.status, x: lx, y: ly };
            }
            return { visible: delta.visible, status: delta.status, x: prev.x, y: prev.y };
          });
          break;
        }
        case "inkDraw": {
          if (delta.shape === "clear") {
            setItems([]);
            break;
          }
          const p = delta.params as Record<string, number>;
          const rect =
            typeof p.x === "number" && typeof p.y === "number" && typeof p.w === "number" && typeof p.h === "number"
              ? toLogicalRect([p.x, p.y, p.w, p.h], delta.monitorOrigin, delta.scale)
              : null;
          const id = `ink_${Date.now()}_${Math.random()}`;
          const item: DrawItem = {
            id,
            shape: delta.shape === "rect" ? "box" : delta.shape,
            rect,
            points: [],
            anchor: null,
            step: null,
            text: null,
            color: resolveColor(delta.color),
            keep: false,
            width: 3,
            straight: false,
            expiresAt: Date.now() + (delta.ttlMs ?? 1500),
          };
          setItems((prev) => [...prev.slice(-23), item]);
          break;
        }
        case "draw": {
          const rect = delta.rect ? toLogicalRect(delta.rect, delta.monitorOrigin, delta.scale) : null;
          const points = delta.points.map((pt) => toLogical(pt, delta.monitorOrigin, delta.scale));
          const anchor = delta.anchor ? toLogical(delta.anchor, delta.monitorOrigin, delta.scale) : null;
          const item: DrawItem = {
            id: delta.id,
            shape: delta.shape,
            rect,
            points,
            anchor,
            step: delta.step,
            text: delta.text,
            color: resolveColor(delta.color),
            keep: delta.keep,
            width: delta.width ?? (delta.shape === "marker" ? 14 : 3),
            straight: delta.straight,
            expiresAt: delta.keep ? null : Date.now() + 6000,
          };
          setItems((prev) => [...prev.filter((x) => x.id !== delta.id).slice(-23), item]);
          break;
        }
        case "eraseId":
          setItems((prev) => prev.filter((x) => x.id !== delta.id));
          break;
        case "eraseRect": {
          const [ex, ey, ew, eh] = delta.rect;
          setItems((prev) =>
            prev.filter((x) => {
              if (!x.rect) return true;
              const [rx, ry, rw, rh] = x.rect;
              const overlaps = rx < ex + ew && rx + rw > ex && ry < ey + eh && ry + rh > ey;
              return !overlaps;
            })
          );
          break;
        }
        case "clearAll":
        case "clearBeforeMove":
          setItems([]);
          break;
      }
    };

    invoke("subscribe_overlay", { onDelta: channel }).catch(() => {});

    const gc = window.setInterval(() => {
      const now = Date.now();
      setItems((prev) => prev.filter((x) => x.expiresAt === null || x.expiresAt > now));
    }, 500);

    return () => window.clearInterval(gc);
  }, []);

  const cards = items.filter((i) => i.shape === "card" || i.shape === "answer");

  return (
    <div className="pointer-events-none fixed inset-0 overflow-hidden bg-transparent" aria-hidden="true">
      <svg className="h-full w-full">
        {items.map((item) => {
          if ((item.shape === "box" || item.shape === "highlight") && item.rect) {
            const [x, y, w, h] = item.rect;
            return (
              <g key={item.id}>
                <rect
                  x={x}
                  y={y}
                  width={w}
                  height={h}
                  rx={8}
                  fill={`${item.color}18`}
                  stroke={item.color}
                  strokeWidth={item.width}
                />
                {item.text && (
                  <g transform={`translate(${x}, ${Math.max(24, y - 8)})`}>
                    <rect x={0} y={-20} width={Math.min(240, item.text.length * 7 + 16)} height={20} rx={6} fill={item.color} />
                    <text x={8} y={-6} fill="#ffffff" fontSize={11} fontWeight={600}>
                      {item.text}
                    </text>
                  </g>
                )}
              </g>
            );
          }

          if (item.shape === "circle" && item.rect) {
            const [x, y, w, h] = item.rect;
            return (
              <circle
                key={item.id}
                cx={x + w / 2}
                cy={y + h / 2}
                r={Math.min(w, h) / 2}
                fill={`${item.color}14`}
                stroke={item.color}
                strokeWidth={item.width}
              />
            );
          }

          if (item.shape === "ellipse" && item.rect) {
            const [x, y, w, h] = item.rect;
            return (
              <ellipse
                key={item.id}
                cx={x + w / 2}
                cy={y + h / 2}
                rx={w / 2}
                ry={h / 2}
                fill={`${item.color}14`}
                stroke={item.color}
                strokeWidth={item.width}
              />
            );
          }

          if (item.shape === "line" && item.points.length >= 2) {
            const [a, b] = item.points;
            return (
              <line
                key={item.id}
                x1={a[0]}
                y1={a[1]}
                x2={b[0]}
                y2={b[1]}
                stroke={item.color}
                strokeWidth={item.width}
                strokeLinecap="round"
              />
            );
          }

          if (item.shape === "arrow" && item.points.length >= 2) {
            const [a, b] = item.points;
            const { path, angle } = arrowArc(a, b, item.straight);
            const size = 14;
            const spread = Math.PI / 7;
            const h1: [number, number] = [b[0] - Math.cos(angle - spread) * size, b[1] - Math.sin(angle - spread) * size];
            const h2: [number, number] = [b[0] - Math.cos(angle + spread) * size, b[1] - Math.sin(angle + spread) * size];
            return (
              <g key={item.id}>
                <path d={path} fill="none" stroke={item.color} strokeWidth={item.width} strokeLinecap="round" />
                <polygon points={`${b[0]},${b[1]} ${h1[0]},${h1[1]} ${h2[0]},${h2[1]}`} fill={item.color} />
              </g>
            );
          }

          if (["stroke", "pen", "marker"].includes(item.shape) && item.points.length >= 2) {
            const path = catmullRomPath(item.points);
            return (
              <path
                key={item.id}
                d={path}
                fill="none"
                stroke={item.color}
                strokeOpacity={item.shape === "marker" ? 0.38 : 0.95}
                strokeWidth={item.width}
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            );
          }

          if (item.shape === "step" && item.anchor) {
            const [ax, ay] = item.anchor;
            return (
              <g key={item.id} transform={`translate(${ax}, ${ay})`}>
                <circle cx={0} cy={0} r={13} fill={item.color} />
                <text x={0} y={4} textAnchor="middle" fill="#ffffff" fontSize={12} fontWeight={700}>
                  {item.step ?? 1}
                </text>
              </g>
            );
          }

          if ((item.shape === "label" || item.shape === "text") && item.anchor && item.text) {
            const [ax, ay] = item.anchor;
            return (
              <g key={item.id} transform={`translate(${ax}, ${ay})`}>
                <rect
                  x={-4}
                  y={-18}
                  width={Math.min(320, item.text.length * 7 + 18)}
                  height={24}
                  rx={8}
                  fill="rgba(24,24,27,0.88)"
                  stroke={item.color}
                  strokeWidth={1.2}
                />
                <text x={5} y={-2} fill="#ffffff" fontSize={12} fontWeight={600}>
                  {item.text}
                </text>
              </g>
            );
          }

          return null;
        })}
      </svg>

      {cards.map((card) => {
        const left = card.anchor ? card.anchor[0] : 28;
        const top = card.anchor ? card.anchor[1] : 28;
        return (
          <div
            key={card.id}
            style={{ left: Math.max(16, left), top: Math.max(16, top), borderColor: card.color }}
            className="fixed max-w-sm rounded-xl border bg-zinc-900/90 px-3.5 py-2.5 text-[12px] leading-relaxed text-zinc-100 shadow-2xl backdrop-blur-md"
          >
            <div className="whitespace-pre-wrap">{card.text}</div>
          </div>
        );
      })}

      {companion.visible && (
        <div
          style={{
            transform: `translate3d(${companion.x}px, ${companion.y}px, 0)`,
            transition: "transform 280ms cubic-bezier(0.22, 1, 0.36, 1)",
          }}
          className="fixed top-0 left-0 flex items-center gap-1.5"
        >
          <span className="inline-flex h-5 w-5 items-center justify-center rounded-full bg-[#ff6b35] shadow-md">
            <span className="h-2 w-2 rounded-full bg-white" />
          </span>
          <span className="rounded-full bg-zinc-900/90 px-2.5 py-0.5 text-[11px] font-medium text-white shadow">
            {companion.status}
          </span>
        </div>
      )}
    </div>
  );
}
