import { useCallback, useEffect, useId, useState } from "react";
import {
  AppItemStatic,
  Badge,
  Button,
  FluentProvider,
  NavDrawer,
  NavDrawerBody,
  NavDrawerFooter,
  NavDrawerHeader,
  NavItem,
  Toast,
  ToastBody,
  ToastTitle,
  Toaster,
  makeStyles,
  mergeClasses,
  shorthands,
  tokens,
  typographyStyles,
  useToastController,
  webDarkTheme,
  webLightTheme,
  type Theme,
} from "@fluentui/react-components";
import {
  Broom20Filled,
  Broom20Regular,
  CopySelect20Filled,
  CopySelect20Regular,
  HardDrive20Filled,
  HardDrive20Regular,
  Settings20Filled,
  Settings20Regular,
  Shield16Regular,
  ShieldCheckmark16Filled,
  Sparkle20Filled,
  bundleIcon,
} from "@fluentui/react-icons";
import { DeleteDialog } from "./components/DeleteDialog";
import { UpdateBanner } from "./components/UpdateBanner";
import * as ipc from "./ipc";
import { AnalyzePage } from "./pages/Analyze/AnalyzePage";
import { CleanerPage } from "./pages/Cleaner/CleanerPage";
import { DuplicatesPage } from "./pages/Duplicates/DuplicatesPage";
import {
  SettingsPage,
  type ThemePreference,
} from "./pages/Settings/SettingsPage";
import {
  AnalyzerProvider,
  useAnalyzer,
  type ToastNotice,
} from "./state/AnalyzerContext";
import type { AppInfo } from "./types";

type NavPage = "analyze" | "duplicates" | "cleaner" | "settings";

const THEME_KEY = "cleania.theme";

const WINDOWS_FONT_BASE =
  '"Segoe UI Variable Text", "Segoe UI", system-ui, -apple-system, sans-serif';

const cleaniaLightTheme: Theme = {
  ...webLightTheme,
  fontFamilyBase: WINDOWS_FONT_BASE,
};

const cleaniaDarkTheme: Theme = {
  ...webDarkTheme,
  fontFamilyBase: WINDOWS_FONT_BASE,
};

const AnalyzeIcon = bundleIcon(HardDrive20Filled, HardDrive20Regular);
const DuplicatesIcon = bundleIcon(CopySelect20Filled, CopySelect20Regular);
const CleanerIcon = bundleIcon(Broom20Filled, Broom20Regular);
const SettingsIcon = bundleIcon(Settings20Filled, Settings20Regular);

const useStyles = makeStyles({
  providerMica: {
    backgroundColor: "transparent",
  },
  shell: {
    display: "flex",
    width: "100vw",
    height: "100vh",
    minWidth: "960px",
    minHeight: "600px",
    overflow: "hidden",
    backgroundColor: tokens.colorNeutralBackground2,
    color: tokens.colorNeutralForeground1,
  },
  shellMica: {
    backgroundColor: "transparent",
  },
  navDrawer: {
    width: "220px",
    flexShrink: 0,
    backgroundColor: "transparent",
    borderRightStyle: "none",
  },
  navHeader: {
    paddingTop: tokens.spacingVerticalM,
    paddingBottom: tokens.spacingVerticalS,
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
  },
  appItem: {
    ...typographyStyles.subtitle2,
    fontFamily: '"Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif',
    color: tokens.colorNeutralForeground1,
    backgroundColor: "transparent",
  },
  appIcon: {
    color: tokens.colorBrandForeground1,
    display: "inline-flex",
    alignItems: "center",
  },
  navBody: {
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    rowGap: tokens.spacingVerticalXXS,
  },
  navItem: {
    backgroundColor: "transparent",
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
    ":active": {
      backgroundColor: tokens.colorSubtleBackgroundPressed,
    },
  },
  navItemSelected: {
    backgroundColor: tokens.colorSubtleBackgroundSelected,
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  navFooter: {
    paddingTop: tokens.spacingVerticalS,
    paddingBottom: tokens.spacingVerticalM,
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    display: "flex",
    flexDirection: "column",
    rowGap: tokens.spacingVerticalXS,
  },
  adminBadgeRow: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalSNudge,
    paddingTop: tokens.spacingVerticalXXS,
    paddingBottom: tokens.spacingVerticalXXS,
    paddingLeft: tokens.spacingHorizontalXS,
    paddingRight: tokens.spacingHorizontalXS,
  },
  adminIcon: {
    color: tokens.colorBrandForeground1,
    flexShrink: 0,
  },
  adminBtn: {
    justifyContent: "flex-start",
    whiteSpace: "nowrap",
  },
  content: {
    flex: 1,
    minWidth: 0,
    minHeight: 0,
    marginTop: tokens.spacingVerticalS,
    borderTopLeftRadius: tokens.borderRadiusLarge,
    borderTopWidth: tokens.strokeWidthThin,
    borderTopStyle: "solid",
    borderTopColor: tokens.colorNeutralStroke2,
    borderLeftWidth: tokens.strokeWidthThin,
    borderLeftStyle: "solid",
    borderLeftColor: tokens.colorNeutralStroke2,
    backgroundColor: tokens.colorNeutralBackground1,
    overflow: "hidden",
    display: "flex",
    flexDirection: "column",
    "@media (forced-colors: active)": {
      ...shorthands.borderColor("CanvasText"),
    },
  },
  contentMica: {
    backgroundColor: tokens.colorNeutralBackgroundAlpha2,
  },
  pageSlot: {
    flex: 1,
    minHeight: 0,
    minWidth: 0,
    display: "flex",
    flexDirection: "column",
  },
  hidden: {
    display: "none",
  },
});

function readThemePreference(): ThemePreference {
  // ?theme= overrides the saved choice (used for screenshots).
  const param = new URLSearchParams(window.location.search).get("theme");
  if (param === "dark" || param === "light") return param;
  const saved = window.localStorage.getItem(THEME_KEY);
  return saved === "dark" || saved === "light" ? saved : "system";
}

/** Saved theme choice plus whether the UI should render dark right now. */
function useTheme(): [ThemePreference, (t: ThemePreference) => void, boolean] {
  const [pref, setPref] = useState<ThemePreference>(readThemePreference);
  const [systemDark, setSystemDark] = useState(
    () => window.matchMedia("(prefers-color-scheme: dark)").matches
  );

  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const listener = (e: MediaQueryListEvent) => setSystemDark(e.matches);
    mq.addEventListener("change", listener);
    return () => mq.removeEventListener("change", listener);
  }, []);

  // Title bar and Mica follow the native window theme, so keep it in step.
  useEffect(() => {
    ipc.setWindowTheme(pref === "system" ? null : pref).catch(() => {
      // ignore: the page theme still applies
    });
  }, [pref]);

  const choose = useCallback((next: ThemePreference) => {
    setPref(next);
    if (next === "system") window.localStorage.removeItem(THEME_KEY);
    else window.localStorage.setItem(THEME_KEY, next);
  }, []);

  return [pref, choose, pref === "system" ? systemDark : pref === "dark"];
}

interface ShellInnerProps {
  isDark: boolean;
  themePref: ThemePreference;
  onThemeChange: (theme: ThemePreference) => void;
  appInfo: AppInfo;
  onRefreshAppInfo: () => void;
  onToast: (t: ToastNotice) => void;
}

function ShellInner({
  isDark,
  themePref,
  onThemeChange,
  appInfo,
  onRefreshAppInfo,
  onToast,
}: ShellInnerProps) {
  const styles = useStyles();
  const { pendingDelete, deleting, cancelDelete, confirmDelete, scanCount } =
    useAnalyzer();

  const [page, setPage] = useState<NavPage>("analyze");
  const [cleanerVisited, setCleanerVisited] = useState(false);

  const selectPage = (next: NavPage) => {
    setPage(next);
    if (next === "cleaner") setCleanerVisited(true);
  };

  const handleRelaunchAdmin = async () => {
    try {
      await ipc.relaunchAdmin();
      onRefreshAppInfo();
    } catch (err) {
      onToast({
        intent: "error",
        title: "Could not restart as administrator",
        body: String(err),
      });
    }
  };

  return (
    <div
      className={mergeClasses(styles.shell, appInfo.mica && styles.shellMica)}
    >
      <NavDrawer
        open
        type="inline"
        selectedValue={page}
        onNavItemSelect={(_ev, data) => {
          if (data.value) {
            selectPage(data.value as NavPage);
          }
        }}
        className={styles.navDrawer}
        aria-label="Main navigation"
      >
        <NavDrawerHeader className={styles.navHeader}>
          <AppItemStatic
            className={styles.appItem}
            icon={
              <span className={styles.appIcon}>
                <Sparkle20Filled />
              </span>
            }
          >
            Cleania
          </AppItemStatic>
        </NavDrawerHeader>

        <NavDrawerBody className={styles.navBody}>
          <NavItem
            value="analyze"
            icon={<AnalyzeIcon />}
            className={mergeClasses(
              styles.navItem,
              page === "analyze" && styles.navItemSelected
            )}
          >
            Analyze
          </NavItem>
          <NavItem
            value="duplicates"
            icon={<DuplicatesIcon />}
            className={mergeClasses(
              styles.navItem,
              page === "duplicates" && styles.navItemSelected
            )}
          >
            Duplicates
          </NavItem>
          <NavItem
            value="cleaner"
            icon={<CleanerIcon />}
            className={mergeClasses(
              styles.navItem,
              page === "cleaner" && styles.navItemSelected
            )}
          >
            Cleaner
          </NavItem>
        </NavDrawerBody>

        <NavDrawerFooter className={styles.navFooter}>
          <NavItem
            value="settings"
            icon={<SettingsIcon />}
            className={mergeClasses(
              styles.navItem,
              page === "settings" && styles.navItemSelected
            )}
          >
            Settings
          </NavItem>
          {appInfo.admin ? (
            <div className={styles.adminBadgeRow}>
              <ShieldCheckmark16Filled className={styles.adminIcon} />
              <Badge appearance="tint" color="brand" size="small">
                Administrator
              </Badge>
            </div>
          ) : (
            <Button
              size="small"
              appearance="subtle"
              icon={<Shield16Regular />}
              className={styles.adminBtn}
              onClick={() => void handleRelaunchAdmin()}
            >
              Restart as administrator
            </Button>
          )}
        </NavDrawerFooter>
      </NavDrawer>

      <main
        className={mergeClasses(
          styles.content,
          appInfo.mica && styles.contentMica
        )}
      >
        <UpdateBanner />
        <div
          className={mergeClasses(
            styles.pageSlot,
            page !== "analyze" && styles.hidden
          )}
        >
          <AnalyzePage isDark={isDark} onToast={onToast} />
        </div>

        <div
          className={mergeClasses(
            styles.pageSlot,
            page !== "duplicates" && styles.hidden
          )}
        >
          <DuplicatesPage
            onGoAnalyze={() => selectPage("analyze")}
            onToast={onToast}
          />
        </div>

        {(cleanerVisited || scanCount > 0) && (
          <div
            className={mergeClasses(
              styles.pageSlot,
              page !== "cleaner" && styles.hidden
            )}
          >
            <CleanerPage onAdminChanged={onRefreshAppInfo} scanToken={scanCount} />
          </div>
        )}

        {page === "settings" && (
          <div className={styles.pageSlot}>
            <SettingsPage theme={themePref} onThemeChange={onThemeChange} />
          </div>
        )}
      </main>

      <DeleteDialog
        pending={pendingDelete}
        deleting={deleting}
        onCancel={cancelDelete}
        onConfirm={() => void confirmDelete()}
      />
    </div>
  );
}

export function App() {
  const styles = useStyles();
  const [themePref, setThemePref, isDark] = useTheme();
  const toasterId = useId();
  const { dispatchToast } = useToastController(toasterId);

  const [info, setInfo] = useState<AppInfo>({
    version: "0.2.0",
    admin: false,
    mica: false,
    launchedFromWsl: false,
  });

  const refreshAppInfo = useCallback(() => {
    ipc
      .appInfo()
      .then((res) => {
        setInfo(res);
        document.documentElement.dataset.mica = res.mica ? "true" : "false";
      })
      .catch(() => {
        // ignore
      });
  }, []);

  useEffect(() => {
    refreshAppInfo();
  }, [refreshAppInfo]);

  const handleToast = useCallback(
    (notice: ToastNotice) => {
      dispatchToast(
        <Toast>
          <ToastTitle>{notice.title}</ToastTitle>
          {notice.body && <ToastBody>{notice.body}</ToastBody>}
        </Toast>,
        {
          intent: notice.intent,
          timeout: notice.intent === "error" ? 6000 : 3500,
        }
      );
    },
    [dispatchToast]
  );

  return (
    <FluentProvider
      theme={isDark ? cleaniaDarkTheme : cleaniaLightTheme}
      // Fluent copies this className onto every portal; keep sizing in `style`
      // or the portals stretch over the whole window and swallow clicks.
      className={mergeClasses(info.mica && styles.providerMica)}
      style={{ height: "100%" }}
    >
      <AnalyzerProvider onToast={handleToast}>
        <ShellInner
          isDark={isDark}
          themePref={themePref}
          onThemeChange={setThemePref}
          appInfo={info}
          onRefreshAppInfo={refreshAppInfo}
          onToast={handleToast}
        />
      </AnalyzerProvider>
      <Toaster toasterId={toasterId} position="bottom-end" />
    </FluentProvider>
  );
}
