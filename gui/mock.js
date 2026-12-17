(function () {
  "use strict";

  if (typeof window.ipc !== "undefined") {
    return;
  }

  const params = new URLSearchParams(window.location.search);
  let mockAdmin = params.get("admin") === "1";
  const mockLaunchedFromWsl = params.get("wsl") !== "0";

  let settings = {
    devRoots: ["wsl:Ubuntu-24.04:/home/rashoelfa/DATA/Projects"],
    paths: [],
    devCaches: true,
    docker: false,
  };

  let drive = {
    letter: "C:",
    totalBytes: 511101108224, // 476.0 GB
    freeBytes: 31782305792, // 29.6 GB
  };

  let wslDiskFileBytes = 109521666048; // 102.0 GB
  const wslDiskUsedBytes = 67967057920; // 63.3 GB

  let lastReport = null;

  function emit(event) {
    if (typeof window.onEngine === "function") {
      window.onEngine(event);
    }
  }

  const PYCACHE_ITEMS = [
    ["palworld_save_pal/game/__pycache__", 272384],
    ["palworld_save_pal/state/__pycache__", 215040],
    ["palworld_save_pal/ws/__pycache__", 184320],
    ["palworld_save_pal/ws/handlers/__pycache__", 163840],
    ["palworld_save_pal/utils/__pycache__", 126976],
    ["palworld_save_pal/editor/__pycache__", 98304],
    ["palworld_save_pal/dto/__pycache__", 86016],
    ["palworld_save_pal/db/__pycache__", 65536],
    ["palworld_save_pal/db/models/__pycache__", 53248],
    ["palworld_save_pal/server/__pycache__", 40960],
    ["palworld_save_pal/cli/__pycache__", 28672],
    ["palworld_save_pal/config/__pycache__", 20480],
    ["palworld_save_pal/logging/__pycache__", 14336],
    ["palworld_save_pal/__pycache__", 10240],
  ];

  function buildReport(options) {
    const opts = options || settings;
    const groups = [];

    groups.push({
      id: "windows",
      title: "Windows",
      items: [
        {
          id: "win.temp",
          title: "Temporary files",
          location: "C:\\Users\\rashoelfa\\AppData\\Local\\Temp",
          bytes: 4294967296, // 4.0 GB
          selected: true,
          needsAdmin: false,
          note: null,
        },
        {
          id: "win.sysTemp",
          title: "Windows temporary files",
          location: "C:\\Windows\\Temp",
          bytes: 0,
          selected: true,
          needsAdmin: true,
          note: null,
        },
        {
          id: "win.update",
          title: "Update downloads",
          location: "C:\\Windows\\SoftwareDistribution\\Download",
          bytes: 1363149, // 1.3 MB
          selected: true,
          needsAdmin: true,
          note: null,
        },
        {
          id: "win.dumps",
          title: "Crash dumps",
          location: "C:\\Users\\rashoelfa\\AppData\\Local\\CrashDumps",
          bytes: 1073741824, // 1.0 GB
          selected: true,
          needsAdmin: false,
          note: null,
        },
        {
          id: "win.recycle",
          title: "Recycle bin",
          location: "C:\\$Recycle.Bin",
          bytes: 2362232013, // 2.2 GB
          selected: false,
          needsAdmin: false,
          note: null,
        },
      ],
    });

    groups.push({
      id: "wsl:Ubuntu-24.04",
      title: "Ubuntu-24.04",
      items: [
        {
          id: "wsl.ubuntu.apt",
          title: "apt cache",
          location: "/var/cache/apt/archives",
          bytes: 156237824, // 149.0 MB
          selected: true,
          needsAdmin: false,
          note: null,
        },
        {
          id: "wsl.ubuntu.journal",
          title: "old journal logs",
          location: "/var/log/journal",
          bytes: 400556032, // 382.0 MB
          selected: true,
          needsAdmin: false,
          note: null,
        },
        {
          id: "wsl.ubuntu.tmp",
          title: "old temporary files",
          location: "/tmp",
          bytes: 905216, // 884.0 KB
          selected: true,
          needsAdmin: false,
          note: null,
        },
      ],
    });

    if (Array.isArray(opts.devRoots) && opts.devRoots.length > 0) {
      const devItems = [
        {
          id: "dev.cleanup.target",
          title: "target",
          location: "/home/rashoelfa/DATA/Projects/cleanup/target",
          bytes: 31352422, // 29.9 MB
          selected: true,
          needsAdmin: false,
          note: null,
        },
      ];
      for (let i = 0; i < PYCACHE_ITEMS.length; i += 1) {
        devItems.push({
          id: "dev.pycache." + (i + 1),
          title: "__pycache__",
          location:
            "/home/rashoelfa/DATA/Projects/palworld-save-pal/" +
            PYCACHE_ITEMS[i][0],
          bytes: PYCACHE_ITEMS[i][1],
          selected: true,
          needsAdmin: false,
          note: null,
        });
      }
      groups.push({
        id: "dev",
        title: "Project build folders",
        items: devItems,
      });
    }

    if (opts.devCaches) {
      groups.push({
        id: "caches",
        title: "Package caches",
        items: [
          {
            id: "cache.npm",
            title: "npm cache",
            location: "C:\\Users\\rashoelfa\\AppData\\Local\\npm-cache",
            bytes: 272420045, // 259.8 MB
            selected: true,
            needsAdmin: false,
            note: null,
          },
          {
            id: "cache.uv",
            title: "uv cache",
            location: "~/.cache/uv",
            bytes: 433061888, // 413.0 MB
            selected: true,
            needsAdmin: false,
            note: null,
          },
          {
            id: "cache.cargo",
            title: "cargo registry",
            location: "~/.cargo/registry",
            bytes: 403701760, // 385.0 MB
            selected: true,
            needsAdmin: false,
            note: null,
          },
          {
            id: "cache.zig",
            title: "zig cache",
            location: "~/.cache/zig",
            bytes: 66060288, // 63.0 MB
            selected: true,
            needsAdmin: false,
            note: null,
          },
        ],
      });
    }

    if (Array.isArray(opts.paths) && opts.paths.length > 0) {
      groups.push({
        id: "custom",
        title: "Your selections",
        items: opts.paths.map(function (p, idx) {
          const parts = p.split(/[\\/]+/).filter(Boolean);
          const name = parts.length > 0 ? parts[parts.length - 1] : p;
          return {
            id: "custom." + idx,
            title: name,
            location: p,
            bytes: 188743680, // 180.0 MB
            selected: true,
            needsAdmin: false,
            note: null,
          };
        }),
      });
    }

    groups.push({
      id: "vmdisks",
      title: "Other VM disks",
      items: [
        {
          id: "vmdisk.swap",
          title: "swap.vhdx",
          location:
            "C:\\Users\\rashoelfa\\AppData\\Local\\Temp\\6BCA92E1-4F2A-4D8C-9E3B-1A2B3C4D5E6F\\swap.vhdx",
          bytes: 37748736, // 36.0 MB
          selected: false,
          needsAdmin: false,
          note: "In use while WSL runs.",
        },
      ],
    });

    return {
      drive: {
        letter: drive.letter,
        totalBytes: drive.totalBytes,
        freeBytes: drive.freeBytes,
      },
      admin: mockAdmin,
      launchedFromWsl: mockLaunchedFromWsl,
      groups: groups,
      wslDisks: [
        {
          distro: "Ubuntu-24.04",
          path: "C:\\Users\\rashoelfa\\AppData\\Local\\Packages\\CanonicalGroupLimited.Ubuntu24.04LTS_79rhkp1fndgsc\\LocalState\\ext4.vhdx",
          fileBytes: wslDiskFileBytes,
          usedBytes: wslDiskUsedBytes,
        },
      ],
      errors: [
        "Docker on Windows isn't running",
        "Docker in Ubuntu-24.04 isn't running",
      ],
    };
  }

  function findItemBytes(id) {
    if (!lastReport) return 0;
    for (const group of lastReport.groups) {
      for (const item of group.items) {
        if (item.id === id) return item.bytes;
      }
    }
    return 0;
  }

  function runScan(options) {
    emit({ type: "scanStarted" });
    setTimeout(function () {
      lastReport = buildReport(options);
      emit({ type: "scanResult", report: lastReport });
    }, 600);
  }

  function runClean(ids) {
    const queue = Array.isArray(ids) ? ids.slice() : [];
    const skippedId = queue.includes("win.temp") ? "win.temp" : queue[0];
    const errorId = queue.includes("win.dumps")
      ? "win.dumps"
      : queue.length > 1
        ? queue[1]
        : null;

    let totalFreed = 0;
    let index = 0;

    function next() {
      if (index >= queue.length) {
        drive = {
          letter: drive.letter,
          totalBytes: drive.totalBytes,
          freeBytes: Math.min(drive.totalBytes, drive.freeBytes + totalFreed),
        };
        emit({
          type: "cleanDone",
          freedBytes: totalFreed,
          drive: {
            letter: drive.letter,
            totalBytes: drive.totalBytes,
            freeBytes: drive.freeBytes,
          },
        });
        return;
      }

      const id = queue[index];
      index += 1;
      emit({ type: "itemStarted", id: id });

      setTimeout(function () {
        const bytes = findItemBytes(id);
        let result;
        if (id === errorId) {
          result = {
            id: id,
            freedBytes: 0,
            skipped: 0,
            error: "In use by another program. Close it and try again.",
          };
        } else if (id === skippedId) {
          const freed = Math.max(0, Math.round(bytes * 0.885));
          totalFreed += freed;
          result = {
            id: id,
            freedBytes: freed,
            skipped: 41,
            error: null,
          };
        } else {
          totalFreed += bytes;
          result = {
            id: id,
            freedBytes: bytes,
            skipped: 0,
            error: null,
          };
        }

        emit({ type: "itemDone", result: result });
        next();
      }, 250);
    }

    next();
  }

  function runCompact() {
    emit({ type: "compactStarted" });
    setTimeout(function () {
      const beforeBytes = wslDiskFileBytes;
      const afterBytes = 68826850918; // 64.1 GB
      const saved = Math.max(0, beforeBytes - afterBytes);
      wslDiskFileBytes = afterBytes;
      drive = {
        letter: drive.letter,
        totalBytes: drive.totalBytes,
        freeBytes: Math.min(drive.totalBytes, drive.freeBytes + saved),
      };
      emit({
        type: "compactDone",
        results: [
          {
            distro: "Ubuntu-24.04",
            beforeBytes: beforeBytes,
            afterBytes: afterBytes,
            error: null,
          },
        ],
        drive: {
          letter: drive.letter,
          totalBytes: drive.totalBytes,
          freeBytes: drive.freeBytes,
        },
      });
    }, 800);
  }

  window.ipc = {
    postMessage: function (raw) {
      let msg;
      try {
        msg = JSON.parse(raw);
      } catch (_err) {
        return;
      }

      switch (msg.cmd) {
        case "ready":
          setTimeout(function () {
            emit({ type: "settings", settings: settings });
          }, 0);
          break;

        case "scan":
          runScan(msg.options);
          break;

        case "clean":
          runClean(msg.ids);
          break;

        case "compact":
          runCompact();
          break;

        case "pickFolder":
          setTimeout(function () {
            emit({
              type: "picked",
              for: msg.for,
              target: "wsl:Ubuntu-24.04:/home/rashoelfa/DATA/Projects",
            });
          }, 0);
          break;

        case "pickFile":
          setTimeout(function () {
            emit({
              type: "rejected",
              target: "C:\\",
              reason: "refusing drive root: C:\\",
            });
          }, 0);
          break;

        case "relaunchAdmin":
          mockAdmin = true;
          runScan(settings);
          break;

        case "saveSettings":
          if (msg.settings) {
            settings = {
              devRoots: Array.isArray(msg.settings.devRoots)
                ? msg.settings.devRoots.slice()
                : [],
              paths: Array.isArray(msg.settings.paths)
                ? msg.settings.paths.slice()
                : [],
              devCaches: Boolean(msg.settings.devCaches),
              docker: Boolean(msg.settings.docker),
            };
          }
          break;
      }
    },
  };
})();
