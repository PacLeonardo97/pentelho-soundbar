import { type PointerEvent as ReactPointerEvent, type RefObject, useRef } from "react";

import { type FloatingCorner, snapToCorner } from "./preferences";

export function useFloatingDrag(
  widgetRef: RefObject<HTMLElement | null>,
  onSnap: (corner: FloatingCorner) => void,
) {
  const dragRef = useRef<{
    pointerId: number;
    startX: number;
    startY: number;
    moved: boolean;
  } | null>(null);

  function onPointerDown(event: ReactPointerEvent<HTMLDivElement>) {
    if ((event.target as HTMLElement).closest("button") || !widgetRef.current) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    dragRef.current = {
      pointerId: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      moved: false,
    };
  }

  function onPointerMove(event: ReactPointerEvent<HTMLDivElement>) {
    const drag = dragRef.current;
    const node = widgetRef.current;
    if (!drag || drag.pointerId !== event.pointerId || !node) return;

    const dx = event.clientX - drag.startX;
    const dy = event.clientY - drag.startY;
    if (Math.abs(dx) > 4 || Math.abs(dy) > 4) drag.moved = true;
    node.style.transform = `translate3d(${dx}px, ${dy}px, 0)`;
  }

  function onPointerEnd(event: ReactPointerEvent<HTMLDivElement>) {
    const drag = dragRef.current;
    const node = widgetRef.current;
    if (!drag || drag.pointerId !== event.pointerId) return;
    dragRef.current = null;
    if (!node) return;
    if (drag.moved) {
      const rect = node.getBoundingClientRect();
      onSnap(
        snapToCorner(
          rect.left + rect.width / 2,
          rect.top + rect.height / 2,
          window.innerWidth,
          window.innerHeight,
        ),
      );
    }

    node.style.transform = "";
  }

  return { onPointerDown, onPointerMove, onPointerEnd };
}
