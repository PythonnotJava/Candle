const icons = {
  cpu: "M5 5H19V19H5ZM9 9H15V15H9ZM9 2V5M15 2V5M9 19V22M15 19V22M2 9H5M2 15H5M19 9H22M19 15H22",
  check: "M4 12L9 17L20 6",
  play: "M6 4L20 12L6 20Z",
  bolt: "M14 2L4 14H11L10 22L20 9H13Z",
  usb: "M12 21V3L9 6M12 3L15 6M12 16L6 12V8M12 14L18 10V7M17 5H19V7H17ZM5 7H7V9H5ZM10 20H14",
  code: "M7 6L2 12L7 18M17 6L22 12L17 18M14 3L10 21",
  file: "M5 3H14L19 8V21H5ZM14 3V8H19M8 12H16M8 16H14",
  folder: "M2 5H9L11 7H22V19H2Z M2 10H22",
  upload: "M4 15V20H20V15M12 16V3M6 9L12 3L18 9",
  download: "M4 15V20H20V15M12 3V16M6 10L12 16L18 10",
  term: "M4 6L10 12L4 18M12 18H20",
  reset: "M4 10A8 8 0 1 1 6 18M4 4V10H10",
  send: "M3 4L22 12L3 20L6 12ZM6 12H17",
  help: "M21 12A9 9 0 1 1 3 12A9 9 0 1 1 21 12M9 9A3 3 0 1 1 13 12Q12 12 12 14M12 17V17.1",
  wave: "M2 12H6L9 4L15 20L18 12H22",
  clock: "M21 12A9 9 0 1 1 3 12A9 9 0 1 1 21 12M12 6V12L16 14",
  sun: "M17 12A5 5 0 1 1 7 12A5 5 0 1 1 17 12M12 2V4M12 20V22M2 12H4M20 12H22M5 5L6 6M18 18L19 19M5 19L6 18M18 6L19 5",
  tools: "M4 4H10V10H4ZM14 4H20V10H14ZM4 14H10V20H4ZM14 14H20V20H14Z",
};
export function decorate() {
  for (const icon of document.querySelectorAll("i[data-i]:empty"))
    icon.innerHTML =
      '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" stroke-linecap="round"><path d="' +
      (icons[icon.dataset.i] || icons.file) +
      '"/></svg>';
}
export function diagram(arm) {
  const rows = Array.from({ length: 14 }, (_, i) => 13 + i * 10);
  return (
    '<svg viewBox="0 0 160 88"><defs><linearGradient id="metal" x2=".8" y2="1"><stop stop-color="#ced6e0"/><stop offset=".55" stop-color="#818e9c"/><stop offset="1" stop-color="#adbac8"/></linearGradient></defs><rect x="5" y="3" width="150" height="82" rx="5" fill="' +
    (arm ? "#144779" : "#18524f") +
    '" stroke="#3f8a7f"/>' +
    [11, 77]
      .map((y) =>
        rows
          .map(
            (x) =>
              '<circle cx="' +
              x +
              '" cy="' +
              y +
              '" r="3" stroke="#d9b171" stroke-width="1.6" fill="#0e1d26"/>',
          )
          .join(""),
      )
      .join("") +
    '<rect y="32" x="0" width="25" height="24" rx="3" fill="url(#metal)"/><rect x="28" y="34" width="12" height="20" rx="1" fill="#111c23"/>' +
    [19, 59]
      .map(
        (y) =>
          '<rect x="14" y="' +
          y +
          '" width="14" height="11" fill="#a5b9bb" rx="2"/><circle cx="21" cy="' +
          (y + 5.5) +
          '" r="4.5" fill="#19242b"/>',
      )
      .join("") +
    '<path stroke="#4c8a78" fill="none" d="M30 24H46L63 41H112M32 64H48L63 49H115M39 30V23H77M40 60V67H102M50 14V32M50 74V56"/>' +
    rows
      .slice(3, 11)
      .map(
        (x) =>
          '<rect x="' +
          x +
          '" y="19" width="4" height="7" fill="#c6b087"/><rect x="' +
          x +
          '" y="62" width="4" height="7" fill="#c6b087"/>',
      )
      .join("") +
    '<rect x="62" y="20" width="83" height="48" rx="2" fill="#132733"/><path stroke="#b9aa83" stroke-width="2" fill="none" d="M126 28H140V34H130V40H140V46H130V52H140V58H126"/><rect x="62" y="21" width="61" height="46" rx="2" fill="' +
    (arm ? "#27323c" : "url(#metal)") +
    '"/><text x="68" y="42" font-family="monospace" fill="' +
    (arm ? "#b8ccd8" : "#233441") +
    '" font-size="9" font-weight="bold">' +
    (arm ? "STM32F1" : "ESP32-C3") +
    '</text><path stroke="#465465" d="M68 49H114M68 52H98M68 55H106"/><circle cx="49" cy="43" r="3" fill="#ff9965"/></svg>'
  );
}
