// The first-use guide: one popup per step, beside the part of the screen the step is about
// (the element with data-tour="<key>"). Shown until VRCT gets its first answer or it is skipped / finished
// (config.steps_hidden); the settings page starts it again.

/// ① listen address and port, ② start, ③ download models (settings > models), ④ the URLs and ⑤ the key in VRCT
export const TOUR = [
    { key: "listen", page: "main" },
    { key: "start", page: "main" },
    { key: "download", page: "settings", tab: "models" },
    { key: "urls", page: "main" },
    { key: "key", page: "main" },
];

/// Where the guide goes on "next", "skip" or "restart": { hide } at the end or on skip, otherwise the step
/// and the screen it is on
export function tourMove(index, action) {
    if (action === "skip") return { hide: true };
    const to = action === "restart" ? 0 : index + 1;
    if (to >= TOUR.length) return { hide: true };
    const { page, tab } = TOUR[to];
    return { index: to, settings: page === "settings", tab };
}

/// The popup's place: under, over, right of or left of the target (the first that fits in the window without
/// covering it), else at the window's bottom. All in CSS px; target is a DOMRect-like box or null.
export function placePopup(target, box, view, gap = 8, margin = 8) {
    const clamp = (v, lo, hi) => Math.max(lo, Math.min(v, hi));
    const t = target ?? { left: view.width / 2, right: view.width / 2, top: view.height / 2, bottom: view.height / 2 };
    const x = clamp((t.left + t.right) / 2 - box.width / 2, margin, view.width - box.width - margin);
    const y = clamp((t.top + t.bottom) / 2 - box.height / 2, margin, view.height - box.height - margin);
    if (!target) return { side: "center", left: x, top: y };
    const options = [
        { side: "bottom", left: x, top: t.bottom + gap },
        { side: "top", left: x, top: t.top - gap - box.height },
        { side: "right", left: t.right + gap, top: y },
        { side: "left", left: t.left - gap - box.width, top: y },
    ];
    const fits = (o) => o.left >= margin - 0.5 && o.top >= margin - 0.5
        && o.left + box.width <= view.width - margin + 0.5 && o.top + box.height <= view.height - margin + 0.5;
    return options.find(fits) ?? { side: "over", left: x, top: view.height - box.height - margin };
}
