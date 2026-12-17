(function () {
  "use strict";

  const COLLAPSE_LIMIT = 6;

  const state = {
    settings: {
      devRoots: [],
      paths: [],
      devCaches: true,
      docker: false,
    },
    report: null,
    selectedIds: new Set(),
    expandedGroups: new Set(),
    phase: "idle", // "idle" | "scanning" | "cleaning" | "compacting"
    itemState: new Map(), // id -> { status: "cleaning" | "done", result? }
    compactConfirm: false,
    statusMessage: null, // { text, kind: "ok" | "err" | "plain" }
    pickErrorTimer: null,
    displayedFreeBytes: null,
    animFrame: null,
    settleTimer: null,
  };

  const dom = {};

  function send(cmd) {
    if (window.ipc && typeof window.ipc.postMessage === "function") {
      window.ipc.postMessage(JSON.stringify(cmd));
    }
  }

  function prefersReducedMotion() {
    return (
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
    );
  }

  function formatBytes(bytes) {
    if (!Number.isFinite(bytes) || bytes <= 0) {
      return "0 B";
    }
    if (bytes < 1024) {
      return Math.round(bytes) + " B";
    }
    const units = ["B", "KB", "MB", "GB", "TB"];
    let value = bytes;
    let unitIndex = 0;
    while (value >= 1024 && unitIndex < units.length - 1) {
      value /= 1024;
      unitIndex += 1;
    }
    return value.toFixed(1) + " " + units[unitIndex];
  }

  function shortPathLabel(target) {
    let clean = String(target || "");
    const wslMatch = /^wsl:([^:]+):(.*)$/.exec(clean);
    if (wslMatch) {
      clean = wslMatch[2];
    }
    const sep = clean.includes("\\") ? "\\" : "/";
    const parts = clean.split(/[\\/]+/).filter(Boolean);
    if (parts.length >= 2) {
      return parts.slice(-2).join(sep);
    }
    return clean || target;
  }

  function buildScanSentence() {
    const parts = ["Windows"];
    const distros = new Set();

    if (state.report && Array.isArray(state.report.wslDisks)) {
      for (const disk of state.report.wslDisks) {
        if (disk && disk.distro) {
          distros.add(disk.distro);
        }
      }
    }
    if (distros.size === 0) {
      const allPaths = []
        .concat(state.settings.devRoots || [])
        .concat(state.settings.paths || []);
      for (const entry of allPaths) {
        const m = /^wsl:([^:]+):/.exec(entry);
        if (m) {
          distros.add(m[1]);
        }
      }
    }
    if (distros.size > 0) {
      for (const d of distros) {
        parts.push(d);
      }
    } else {
      parts.push("WSL");
    }

    if (state.settings.devRoots && state.settings.devRoots.length > 0) {
      parts.push("your project folders");
    }
    if (state.settings.devCaches) {
      parts.push("package caches");
    }
    if (state.settings.docker) {
      parts.push("Docker");
    }
    if (state.settings.paths && state.settings.paths.length > 0) {
      parts.push("your selections");
    }

    if (parts.length === 1) {
      return "Checking " + parts[0];
    }
    return (
      "Checking " +
      parts.slice(0, -1).join(", ") +
      " and " +
      parts[parts.length - 1]
    );
  }

  function isSelectable(item) {
    if (!state.report) return false;
    return !item.needsAdmin || Boolean(state.report.admin);
  }

  function findItem(id) {
    if (!state.report || !Array.isArray(state.report.groups)) return null;
    for (const group of state.report.groups) {
      for (const item of group.items) {
        if (item.id === id) return item;
      }
    }
    return null;
  }

  function computeSelectedBytes() {
    if (!state.report || !Array.isArray(state.report.groups)) return 0;
    let total = 0;
    for (const group of state.report.groups) {
      for (const item of group.items) {
        if (isSelectable(item) && state.selectedIds.has(item.id)) {
          total += Number(item.bytes) || 0;
        }
      }
    }
    return total;
  }

  function animateFreeNumber(fromBytes, toBytes) {
    if (state.animFrame !== null) {
      cancelAnimationFrame(state.animFrame);
      state.animFrame = null;
    }

    if (
      prefersReducedMotion() ||
      fromBytes === null ||
      fromBytes === toBytes
    ) {
      dom.freeValue.textContent = formatBytes(toBytes);
      state.displayedFreeBytes = toBytes;
      return;
    }

    const duration = 600;
    const start = performance.now();

    function step(now) {
      const t = Math.min(1, (now - start) / duration);
      const eased = 1 - Math.pow(1 - t, 3);
      const current = fromBytes + (toBytes - fromBytes) * eased;
      dom.freeValue.textContent = formatBytes(current);
      if (t < 1) {
        state.animFrame = requestAnimationFrame(step);
      } else {
        state.animFrame = null;
        dom.freeValue.textContent = formatBytes(toBytes);
        state.displayedFreeBytes = toBytes;
      }
    }

    state.animFrame = requestAnimationFrame(step);
  }

  function updateMeter(opts) {
    const options = opts || {};
    const letter =
      state.report && state.report.drive && state.report.drive.letter
        ? state.report.drive.letter
        : "C:";

    if (state.phase === "scanning" || !state.report) {
      if (state.animFrame !== null) {
        cancelAnimationFrame(state.animFrame);
        state.animFrame = null;
      }
      dom.freeValue.textContent = "Measuring " + letter;
      dom.freeLabel.hidden = true;
      dom.meterLegend.hidden = true;
      dom.scanBar.hidden = state.phase !== "scanning";
      if (!state.report) {
        dom.segUsed.style.width = "0%";
        dom.segSelected.style.width = "0%";
      }
      return;
    }

    dom.scanBar.hidden = true;
    dom.freeLabel.hidden = false;
    dom.freeLabel.textContent = "free on " + letter;
    dom.meterLegend.hidden = false;

    const total = Math.max(1, Number(state.report.drive.totalBytes) || 1);
    const free = Math.min(
      total,
      Math.max(0, Number(state.report.drive.freeBytes) || 0)
    );
    const usedTotal = Math.max(0, total - free);
    const selected = Math.min(usedTotal, computeSelectedBytes());
    const usedRemaining = Math.max(0, usedTotal - selected);

    if (options.settle && !prefersReducedMotion()) {
      dom.driveMeter.classList.add("settling");
      clearTimeout(state.settleTimer);
      state.settleTimer = setTimeout(function () {
        dom.driveMeter.classList.remove("settling");
      }, 650);
    }

    dom.segUsed.style.width = ((usedRemaining / total) * 100).toFixed(4) + "%";
    dom.segSelected.style.width = ((selected / total) * 100).toFixed(4) + "%";

    dom.driveMeter.setAttribute(
      "aria-label",
      "Drive " +
        letter +
        " capacity: " +
        formatBytes(free) +
        " free, " +
        formatBytes(selected) +
        " selected to free, " +
        formatBytes(usedRemaining) +
        " used."
    );

    dom.legendUsed.textContent = formatBytes(usedRemaining);
    dom.legendSelected.textContent = formatBytes(selected);
    dom.legendFree.textContent = formatBytes(free);

    if (options.animateFreeFrom != null) {
      animateFreeNumber(options.animateFreeFrom, free);
    } else {
      animateFreeNumber(null, free);
    }
  }

  function renderOptions() {
    const busy = state.phase !== "idle";
    dom.optCaches.checked = Boolean(state.settings.devCaches);
    dom.optDocker.checked = Boolean(state.settings.docker);
    dom.optCaches.disabled = busy;
    dom.optDocker.disabled = busy;
    dom.btnAddDev.disabled = busy;
    dom.btnRescan.disabled = busy;

    dom.devChips.textContent = "";
    const roots = Array.isArray(state.settings.devRoots)
      ? state.settings.devRoots
      : [];

    for (const root of roots) {
      const chip = document.createElement("span");
      chip.className = "chip";

      const label = document.createElement("span");
      label.className = "chip-text";
      label.textContent = shortPathLabel(root);
      label.title = root;

      const removeBtn = document.createElement("button");
      removeBtn.type = "button";
      removeBtn.className = "chip-remove";
      removeBtn.textContent = "\u00D7";
      removeBtn.disabled = busy;
      removeBtn.setAttribute("aria-label", "Remove " + root);
      removeBtn.addEventListener("click", function () {
        if (state.phase !== "idle") return;
        state.settings.devRoots = state.settings.devRoots.filter(function (r) {
          return r !== root;
        });
        saveAndScan();
      });

      chip.appendChild(label);
      chip.appendChild(removeBtn);
      dom.devChips.appendChild(chip);
    }
  }

  function syncGroupCheckbox(group, checkbox) {
    const selectable = group.items.filter(isSelectable);
    const checkedCount = selectable.filter(function (item) {
      return state.selectedIds.has(item.id);
    }).length;

    if (selectable.length === 0) {
      checkbox.disabled = true;
      checkbox.checked = false;
      checkbox.indeterminate = false;
      return;
    }

    checkbox.disabled = state.phase !== "idle";
    if (checkedCount === 0) {
      checkbox.checked = false;
      checkbox.indeterminate = false;
    } else if (checkedCount === selectable.length) {
      checkbox.checked = true;
      checkbox.indeterminate = false;
    } else {
      checkbox.checked = false;
      checkbox.indeterminate = true;
    }
  }

  function renderItemStatus(item, sizeEl, skippedEl) {
    const st = state.itemState.get(item.id);
    sizeEl.className = "item-size";
    skippedEl.hidden = true;
    skippedEl.textContent = "";

    if (!st) {
      sizeEl.textContent = formatBytes(item.bytes);
      return;
    }

    if (st.status === "cleaning") {
      sizeEl.textContent = "Cleaning";
      sizeEl.classList.add("status-cleaning");
      return;
    }

    if (st.status === "done" && st.result) {
      if (st.result.error) {
        sizeEl.textContent = st.result.error;
        sizeEl.classList.add("status-err");
      } else {
        sizeEl.textContent = "Freed " + formatBytes(st.result.freedBytes);
        sizeEl.classList.add("status-ok");
        if (st.result.skipped > 0) {
          skippedEl.textContent =
            st.result.skipped +
            (st.result.skipped === 1
              ? " file in use was skipped"
              : " files in use were skipped");
          skippedEl.hidden = false;
        }
      }
    }
  }

  function buildCustomButtons(busy) {
    const frag = document.createDocumentFragment();

    const addFolder = document.createElement("button");
    addFolder.type = "button";
    addFolder.className = "btn-chip-add";
    addFolder.textContent = "+ Add folder";
    addFolder.disabled = busy;
    addFolder.addEventListener("click", function () {
      if (state.phase !== "idle") return;
      send({ cmd: "pickFolder", for: "path" });
    });

    const addFile = document.createElement("button");
    addFile.type = "button";
    addFile.className = "btn-chip-add";
    addFile.textContent = "+ Add file";
    addFile.disabled = busy;
    addFile.addEventListener("click", function () {
      if (state.phase !== "idle") return;
      send({ cmd: "pickFile", for: "path" });
    });

    frag.appendChild(addFolder);
    frag.appendChild(addFile);
    return frag;
  }

  function renderGroupSection(group, isCustom) {
    const busy = state.phase !== "idle";
    const section = document.createElement("section");
    section.className = "group-section";
    section.dataset.groupId = group.id;

    const header = document.createElement("div");
    header.className = "group-header";

    const headerLeft = document.createElement("div");
    headerLeft.className = "group-header-left";

    const title = document.createElement("h2");
    title.className = "group-title";
    title.textContent = group.title;
    headerLeft.appendChild(title);

    if (isCustom) {
      headerLeft.appendChild(buildCustomButtons(busy));
    }

    header.appendChild(headerLeft);

    if (group.items.length > 0) {
      const headerRight = document.createElement("div");
      headerRight.className = "group-header-right";

      const groupTotal = group.items.reduce(function (sum, it) {
        return sum + (Number(it.bytes) || 0);
      }, 0);

      const sizeSpan = document.createElement("span");
      sizeSpan.className = "group-size";
      sizeSpan.textContent = formatBytes(groupTotal);
      headerRight.appendChild(sizeSpan);

      const checkWrap = document.createElement("label");
      checkWrap.className = "group-check-wrap";
      const groupCheck = document.createElement("input");
      groupCheck.type = "checkbox";
      groupCheck.className = "group-checkbox";
      groupCheck.dataset.groupCheck = group.id;
      groupCheck.setAttribute("aria-label", "Select all in " + group.title);
      syncGroupCheckbox(group, groupCheck);

      groupCheck.addEventListener("change", function () {
        if (state.phase !== "idle") return;
        const selectable = group.items.filter(isSelectable);
        const allChecked = selectable.every(function (it) {
          return state.selectedIds.has(it.id);
        });
        for (const it of selectable) {
          if (allChecked) {
            state.selectedIds.delete(it.id);
          } else {
            state.selectedIds.add(it.id);
          }
        }
        syncCheckboxesInPlace(group.id);
        updateMeter();
        renderFooter();
      });

      checkWrap.appendChild(groupCheck);
      headerRight.appendChild(checkWrap);
      header.appendChild(headerRight);
    }

    section.appendChild(header);

    if (group.items.length === 0) {
      return section;
    }

    const list = document.createElement("ul");
    list.className = "item-list";

    const expanded = state.expandedGroups.has(group.id);
    const shouldCollapse =
      group.items.length > COLLAPSE_LIMIT && !expanded;
    const visibleItems = shouldCollapse
      ? group.items.slice(0, COLLAPSE_LIMIT)
      : group.items;

    for (const item of visibleItems) {
      const selectable = isSelectable(item);
      const li = document.createElement("li");
      li.className = "item-row" + (selectable ? "" : " is-disabled");
      li.dataset.itemId = item.id;

      const main = document.createElement("div");
      main.className = "item-main";

      const checkId = "item-" + item.id.replace(/[^a-zA-Z0-9_-]/g, "_");
      const checkbox = document.createElement("input");
      checkbox.type = "checkbox";
      checkbox.id = checkId;
      checkbox.className = "item-checkbox";
      checkbox.dataset.itemCheck = item.id;
      checkbox.checked = selectable && state.selectedIds.has(item.id);
      checkbox.disabled = !selectable || busy;

      checkbox.addEventListener("change", function () {
        if (state.phase !== "idle" || !selectable) return;
        if (checkbox.checked) {
          state.selectedIds.add(item.id);
        } else {
          state.selectedIds.delete(item.id);
        }
        syncCheckboxesInPlace(group.id);
        updateMeter();
        renderFooter();
      });

      const label = document.createElement("label");
      label.className = "item-label";
      label.htmlFor = checkId;

      const titleSpan = document.createElement("span");
      titleSpan.className = "item-title";
      titleSpan.textContent = item.title;
      label.appendChild(titleSpan);

      if (item.location) {
        const locSpan = document.createElement("span");
        locSpan.className = "item-location";
        locSpan.textContent = item.location;
        locSpan.title = item.location;
        label.appendChild(locSpan);
      }

      const notes = [];
      if (item.needsAdmin && state.report && !state.report.admin) {
        notes.push("Needs administrator");
      }
      if (item.note) {
        notes.push(item.note);
      }
      if (notes.length > 0) {
        const noteSpan = document.createElement("span");
        noteSpan.className = "item-note";
        noteSpan.textContent = notes.join(". ");
        label.appendChild(noteSpan);
      }

      main.appendChild(checkbox);
      main.appendChild(label);

      const side = document.createElement("div");
      side.className = "item-side";

      const sizeCol = document.createElement("div");
      sizeCol.className = "item-size-col";

      const sizeSpan = document.createElement("span");
      sizeSpan.className = "item-size";
      sizeSpan.dataset.itemSize = item.id;

      const skippedSpan = document.createElement("span");
      skippedSpan.className = "item-skipped";
      skippedSpan.dataset.itemSkipped = item.id;

      renderItemStatus(item, sizeSpan, skippedSpan);

      sizeCol.appendChild(sizeSpan);
      sizeCol.appendChild(skippedSpan);
      side.appendChild(sizeCol);

      if (isCustom) {
        const removeCustom = document.createElement("button");
        removeCustom.type = "button";
        removeCustom.className = "item-remove-custom";
        removeCustom.textContent = "\u00D7";
        removeCustom.disabled = busy;
        removeCustom.setAttribute("aria-label", "Remove " + item.location);
        removeCustom.addEventListener("click", function () {
          if (state.phase !== "idle") return;
          state.settings.paths = state.settings.paths.filter(function (p) {
            return p !== item.location;
          });
          saveAndScan();
        });
        side.appendChild(removeCustom);
      }

      li.appendChild(main);
      li.appendChild(side);
      list.appendChild(li);
    }

    section.appendChild(list);

    if (group.items.length > COLLAPSE_LIMIT) {
      const moreRow = document.createElement("div");
      moreRow.className = "show-more-row";

      const moreBtn = document.createElement("button");
      moreBtn.type = "button";
      moreBtn.className = "btn-show-more";
      moreBtn.textContent = shouldCollapse
        ? "Show " + (group.items.length - COLLAPSE_LIMIT) + " more"
        : "Show fewer";
      moreBtn.addEventListener("click", function () {
        if (state.expandedGroups.has(group.id)) {
          state.expandedGroups.delete(group.id);
        } else {
          state.expandedGroups.add(group.id);
        }
        renderSheet();
      });

      moreRow.appendChild(moreBtn);
      section.appendChild(moreRow);
    }

    return section;
  }

  function syncCheckboxesInPlace(groupId) {
    if (!state.report) return;
    const busy = state.phase !== "idle";
    for (const group of state.report.groups) {
      if (groupId && group.id !== groupId) continue;
      const groupCheck = dom.groupsContainer.querySelector(
        '[data-group-check="' + CSS.escape(group.id) + '"]'
      );
      if (groupCheck) {
        syncGroupCheckbox(group, groupCheck);
      }
      for (const item of group.items) {
        const itemCheck = dom.groupsContainer.querySelector(
          '[data-item-check="' + CSS.escape(item.id) + '"]'
        );
        if (itemCheck) {
          const selectable = isSelectable(item);
          itemCheck.checked = selectable && state.selectedIds.has(item.id);
          itemCheck.disabled = !selectable || busy;
        }
      }
    }
  }

  function updateItemRowInPlace(id) {
    const item = findItem(id);
    if (!item) return;
    const sizeEl = dom.groupsContainer.querySelector(
      '[data-item-size="' + CSS.escape(id) + '"]'
    );
    const skippedEl = dom.groupsContainer.querySelector(
      '[data-item-skipped="' + CSS.escape(id) + '"]'
    );
    if (sizeEl && skippedEl) {
      renderItemStatus(item, sizeEl, skippedEl);
    }
  }

  function renderSheet() {
    if (state.phase === "scanning") {
      dom.scanStatus.textContent = buildScanSentence();
      dom.scanStatus.hidden = false;
      dom.groupsContainer.textContent = "";
      dom.errorsContainer.hidden = true;
      return;
    }

    if (!state.report) {
      dom.scanStatus.textContent = buildScanSentence();
      dom.scanStatus.hidden = false;
      dom.groupsContainer.textContent = "";
      dom.errorsContainer.hidden = true;
      return;
    }

    dom.scanStatus.hidden = true;
    dom.groupsContainer.textContent = "";

    const groups = Array.isArray(state.report.groups)
      ? state.report.groups
      : [];
    const hasCustom = groups.some(function (g) {
      return g.id === "custom";
    });
    let customInserted = hasCustom;

    for (const group of groups) {
      if (!customInserted && group.id === "vmdisks") {
        dom.groupsContainer.appendChild(
          renderGroupSection(
            { id: "custom", title: "Your selections", items: [] },
            true
          )
        );
        customInserted = true;
      }
      dom.groupsContainer.appendChild(
        renderGroupSection(group, group.id === "custom")
      );
    }

    if (!customInserted) {
      dom.groupsContainer.appendChild(
        renderGroupSection(
          { id: "custom", title: "Your selections", items: [] },
          true
        )
      );
    }

    const errors = Array.isArray(state.report.errors)
      ? state.report.errors
      : [];
    if (errors.length > 0) {
      const formatted = errors
        .map(function (err) {
          const trimmed = String(err).trim();
          return trimmed.endsWith(".") ? trimmed : trimmed + ".";
        })
        .join(" ");
      dom.errorsContainer.textContent = "Couldn't check: " + formatted;
      dom.errorsContainer.hidden = false;
    } else {
      dom.errorsContainer.hidden = true;
      dom.errorsContainer.textContent = "";
    }
  }

  function renderFooter() {
    const busy = state.phase !== "idle";
    const report = state.report;

    // Admin notice
    if (report && !report.admin) {
      dom.adminNotice.hidden = false;
      dom.btnRelaunchAdmin.disabled = busy;
    } else {
      dom.adminNotice.hidden = true;
    }

    // WSL disk summary
    const disks =
      report && Array.isArray(report.wslDisks) ? report.wslDisks : [];
    if (disks.length > 0) {
      const letter =
        report.drive && report.drive.letter ? report.drive.letter : "C:";
      const sentences = disks.map(function (d) {
        const emptyBytes = Math.max(
          0,
          (Number(d.fileBytes) || 0) - (Number(d.usedBytes) || 0)
        );
        return (
          "WSL disk " +
          d.distro +
          " takes " +
          formatBytes(d.fileBytes) +
          " on " +
          letter +
          ", " +
          formatBytes(emptyBytes) +
          " of it empty."
        );
      });
      dom.wslSummary.textContent = sentences.join(" ");
      dom.wslSummary.hidden = false;
    } else {
      dom.wslSummary.hidden = true;
      dom.wslSummary.textContent = "";
    }

    // Compact button & reason
    let compactAllowed = false;
    let compactReason = "";
    if (report && disks.length > 0) {
      if (report.launchedFromWsl) {
        compactReason =
          "Open this app from Windows, not from a WSL terminal, to compact.";
      } else if (!report.admin) {
        compactReason =
          "Restart as administrator to compact the WSL disk.";
      } else {
        compactAllowed = true;
      }
    }

    if (!compactAllowed) {
      state.compactConfirm = false;
    }

    if (compactReason) {
      dom.compactReason.textContent = compactReason;
      dom.compactReason.hidden = false;
    } else {
      dom.compactReason.hidden = true;
      dom.compactReason.textContent = "";
    }

    dom.compactConfirmNote.hidden = !state.compactConfirm;
    dom.btnCompactCancel.hidden = !state.compactConfirm;
    dom.btnCompactCancel.disabled = busy;

    if (state.phase === "compacting") {
      dom.btnCompact.textContent = "Compacting WSL disk";
      dom.btnCompact.disabled = true;
    } else if (state.compactConfirm) {
      dom.btnCompact.textContent = "Shut down WSL and compact";
      dom.btnCompact.disabled = busy || !compactAllowed;
    } else {
      dom.btnCompact.textContent = "Compact WSL disk";
      dom.btnCompact.disabled = busy || !compactAllowed;
    }

    // Status message
    if (state.statusMessage && state.statusMessage.text) {
      dom.statusMessage.textContent = state.statusMessage.text;
      dom.statusMessage.className = "footer-line";
      if (state.statusMessage.kind === "ok") {
        dom.statusMessage.classList.add("status-ok-text");
      } else if (state.statusMessage.kind === "err") {
        dom.statusMessage.classList.add("status-err-text");
      }
      dom.statusMessage.hidden = false;
    } else {
      dom.statusMessage.hidden = true;
      dom.statusMessage.textContent = "";
    }

    // Primary clean button
    const selectedBytes = computeSelectedBytes();
    if (state.phase === "cleaning") {
      dom.btnClean.textContent = "Cleaning";
      dom.btnClean.disabled = true;
    } else if (busy || !report || selectedBytes <= 0) {
      dom.btnClean.textContent = "Nothing selected";
      dom.btnClean.disabled = true;
    } else {
      dom.btnClean.textContent = "Clean " + formatBytes(selectedBytes);
      dom.btnClean.disabled = false;
    }
  }

  function showPickError(reason) {
    dom.pickError.textContent = reason;
    dom.pickError.hidden = false;
    clearTimeout(state.pickErrorTimer);
    state.pickErrorTimer = setTimeout(function () {
      dom.pickError.hidden = true;
      dom.pickError.textContent = "";
    }, 6000);
  }

  function startScan() {
    state.phase = "scanning";
    state.compactConfirm = false;
    state.statusMessage = null;
    state.itemState.clear();
    renderOptions();
    updateMeter();
    renderSheet();
    renderFooter();
    send({
      cmd: "scan",
      options: {
        devRoots: state.settings.devRoots.slice(),
        paths: state.settings.paths.slice(),
        devCaches: Boolean(state.settings.devCaches),
        docker: Boolean(state.settings.docker),
      },
    });
  }

  function saveAndScan() {
    send({
      cmd: "saveSettings",
      settings: {
        devRoots: state.settings.devRoots.slice(),
        paths: state.settings.paths.slice(),
        devCaches: Boolean(state.settings.devCaches),
        docker: Boolean(state.settings.docker),
      },
    });
    startScan();
  }

  function handleEngineEvent(event) {
    if (!event || typeof event !== "object") return;

    switch (event.type) {
      case "settings": {
        const s = event.settings || {};
        state.settings = {
          devRoots: Array.isArray(s.devRoots) ? s.devRoots.slice() : [],
          paths: Array.isArray(s.paths) ? s.paths.slice() : [],
          devCaches: s.devCaches !== undefined ? Boolean(s.devCaches) : true,
          docker: Boolean(s.docker),
        };
        renderOptions();
        startScan();
        break;
      }

      case "scanStarted": {
        state.phase = "scanning";
        state.compactConfirm = false;
        state.itemState.clear();
        renderOptions();
        updateMeter();
        renderSheet();
        renderFooter();
        break;
      }

      case "scanResult": {
        state.report = event.report;
        state.phase = "idle";
        state.itemState.clear();
        state.selectedIds.clear();
        if (state.report && Array.isArray(state.report.groups)) {
          for (const group of state.report.groups) {
            for (const item of group.items) {
              if (item.selected && isSelectable(item)) {
                state.selectedIds.add(item.id);
              }
            }
          }
        }
        renderOptions();
        updateMeter();
        renderSheet();
        renderFooter();
        break;
      }

      case "itemStarted": {
        state.itemState.set(event.id, { status: "cleaning" });
        updateItemRowInPlace(event.id);
        break;
      }

      case "itemDone": {
        if (event.result && event.result.id) {
          state.itemState.set(event.result.id, {
            status: "done",
            result: event.result,
          });
          updateItemRowInPlace(event.result.id);
        }
        break;
      }

      case "cleanDone": {
        const prevFree =
          state.report && state.report.drive
            ? Number(state.report.drive.freeBytes) || 0
            : null;

        if (state.report && event.drive) {
          state.report.drive = event.drive;
        }

        for (const entry of state.itemState.entries()) {
          const id = entry[0];
          const st = entry[1];
          if (st.status === "done" && st.result && !st.result.error) {
            state.selectedIds.delete(id);
            const item = findItem(id);
            if (item) {
              item.bytes = Math.max(
                0,
                (Number(item.bytes) || 0) - (Number(st.result.freedBytes) || 0)
              );
            }
          }
        }

        state.phase = "idle";
        state.statusMessage = {
          text: "Freed " + formatBytes(event.freedBytes) + ".",
          kind: "ok",
        };
        renderOptions();
        renderSheet(); // group totals drop by what was freed
        // The meter is the result; bring it into view before it animates.
        window.scrollTo({ top: 0, behavior: prefersReducedMotion() ? "auto" : "smooth" });
        updateMeter({ animateFreeFrom: prevFree, settle: true });
        renderFooter();
        break;
      }

      case "compactStarted": {
        state.phase = "compacting";
        state.compactConfirm = false;
        renderOptions();
        syncCheckboxesInPlace();
        renderFooter();
        break;
      }

      case "compactDone": {
        const prevFree =
          state.report && state.report.drive
            ? Number(state.report.drive.freeBytes) || 0
            : null;

        if (state.report && event.drive) {
          state.report.drive = event.drive;
        }

        const results = Array.isArray(event.results) ? event.results : [];
        const errors = [];
        const okParts = [];

        for (const res of results) {
          if (res.error) {
            errors.push(res.distro + ": " + res.error);
          } else {
            const saved = Math.max(
              0,
              (Number(res.beforeBytes) || 0) - (Number(res.afterBytes) || 0)
            );
            okParts.push(
              "Compacted " +
                res.distro +
                " from " +
                formatBytes(res.beforeBytes) +
                " to " +
                formatBytes(res.afterBytes) +
                ", freeing " +
                formatBytes(saved) +
                "."
            );
            if (state.report && Array.isArray(state.report.wslDisks)) {
              for (const disk of state.report.wslDisks) {
                if (disk.distro === res.distro) {
                  disk.fileBytes = res.afterBytes;
                }
              }
            }
          }
        }

        state.phase = "idle";
        if (errors.length > 0) {
          state.statusMessage = {
            text: "Compact failed: " + errors.join("; "),
            kind: "err",
          };
        } else if (okParts.length > 0) {
          state.statusMessage = {
            text: okParts.join(" "),
            kind: "ok",
          };
        }

        renderOptions();
        renderSheet();
        // The meter is the result; bring it into view before it animates.
        window.scrollTo({ top: 0, behavior: prefersReducedMotion() ? "auto" : "smooth" });
        updateMeter({ animateFreeFrom: prevFree, settle: true });
        renderFooter();
        break;
      }

      case "picked": {
        const target = event.target;
        if (!target) break;
        if (event.for === "dev") {
          if (!state.settings.devRoots.includes(target)) {
            state.settings.devRoots.push(target);
          }
          saveAndScan();
        } else if (event.for === "path") {
          if (!state.settings.paths.includes(target)) {
            state.settings.paths.push(target);
          }
          saveAndScan();
        }
        break;
      }

      case "rejected": {
        showPickError(event.reason || "Selection was rejected.");
        break;
      }

      case "error": {
        state.phase = "idle";
        state.statusMessage = {
          text: event.message || "Something went wrong. Try scanning again.",
          kind: "err",
        };
        renderOptions();
        syncCheckboxesInPlace();
        updateMeter();
        renderFooter();
        break;
      }
    }
  }

  window.onEngine = handleEngineEvent;

  document.addEventListener("DOMContentLoaded", function () {
    dom.freeValue = document.getElementById("free-value");
    dom.freeLabel = document.getElementById("free-label");
    dom.btnRescan = document.getElementById("btn-rescan");
    dom.driveMeter = document.getElementById("drive-meter");
    dom.segUsed = document.getElementById("seg-used");
    dom.segSelected = document.getElementById("seg-selected");
    dom.segFree = document.getElementById("seg-free");
    dom.scanBar = document.getElementById("scan-bar");
    dom.meterLegend = document.getElementById("meter-legend");
    dom.legendUsed = document.getElementById("legend-used");
    dom.legendSelected = document.getElementById("legend-selected");
    dom.legendFree = document.getElementById("legend-free");
    dom.optCaches = document.getElementById("opt-caches");
    dom.optDocker = document.getElementById("opt-docker");
    dom.devChips = document.getElementById("dev-chips");
    dom.btnAddDev = document.getElementById("btn-add-dev");
    dom.pickError = document.getElementById("pick-error");
    dom.scanStatus = document.getElementById("scan-status");
    dom.groupsContainer = document.getElementById("groups-container");
    dom.errorsContainer = document.getElementById("errors-container");
    dom.adminNotice = document.getElementById("admin-notice");
    dom.btnRelaunchAdmin = document.getElementById("btn-relaunch-admin");
    dom.wslSummary = document.getElementById("wsl-summary");
    dom.compactReason = document.getElementById("compact-reason");
    dom.compactConfirmNote = document.getElementById("compact-confirm-note");
    dom.statusMessage = document.getElementById("status-message");
    dom.btnCompact = document.getElementById("btn-compact");
    dom.btnCompactCancel = document.getElementById("btn-compact-cancel");
    dom.btnClean = document.getElementById("btn-clean");

    dom.btnRescan.addEventListener("click", function () {
      if (state.phase !== "idle") return;
      startScan();
    });

    dom.optCaches.addEventListener("change", function () {
      if (state.phase !== "idle") return;
      state.settings.devCaches = dom.optCaches.checked;
      saveAndScan();
    });

    dom.optDocker.addEventListener("change", function () {
      if (state.phase !== "idle") return;
      state.settings.docker = dom.optDocker.checked;
      saveAndScan();
    });

    dom.btnAddDev.addEventListener("click", function () {
      if (state.phase !== "idle") return;
      send({ cmd: "pickFolder", for: "dev" });
    });

    dom.btnRelaunchAdmin.addEventListener("click", function () {
      if (state.phase !== "idle") return;
      send({ cmd: "relaunchAdmin" });
    });

    dom.btnCompact.addEventListener("click", function () {
      if (state.phase !== "idle") return;
      if (!state.compactConfirm) {
        state.compactConfirm = true;
        renderFooter();
      } else {
        state.compactConfirm = false;
        state.phase = "compacting";
        state.statusMessage = null;
        renderOptions();
        syncCheckboxesInPlace();
        renderFooter();
        send({ cmd: "compact" });
      }
    });

    dom.btnCompactCancel.addEventListener("click", function () {
      state.compactConfirm = false;
      renderFooter();
    });

    dom.btnClean.addEventListener("click", function () {
      if (state.phase !== "idle" || !state.report) return;
      const ids = [];
      for (const group of state.report.groups) {
        for (const item of group.items) {
          if (isSelectable(item) && state.selectedIds.has(item.id)) {
            ids.push(item.id);
          }
        }
      }
      if (ids.length === 0) return;

      state.phase = "cleaning";
      state.compactConfirm = false;
      state.statusMessage = null;
      state.itemState.clear();
      renderOptions();
      syncCheckboxesInPlace();
      renderFooter();
      send({ cmd: "clean", ids: ids });
    });

    send({ cmd: "ready" });
  });
})();
