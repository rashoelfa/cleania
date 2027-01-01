import {
  Button,
  Checkbox,
  Menu,
  MenuButton,
  MenuItem,
  MenuList,
  MenuPopover,
  MenuTrigger,
  MessageBar,
  MessageBarBody,
  Spinner,
  Tooltip,
  makeStyles,
  mergeClasses,
  shorthands,
  tokens,
  typographyStyles,
} from "@fluentui/react-components";
import {
  Add16Regular,
  Apps20Regular,
  Archive20Regular,
  ChevronRight16Regular,
  Code20Regular,
  Cube20Regular,
  Dismiss12Regular,
  Folder20Regular,
  Globe20Regular,
  HardDrive20Regular,
  Server20Regular,
  Shield16Regular,
  Window20Regular,
} from "@fluentui/react-icons";
import { formatBytes } from "../../lib/format";
import type { CleanResult, Group, Item } from "../../types";

export const SHOW_MORE_LIMIT = 6;

export interface ItemProgress {
  status: "cleaning" | "done";
  result?: CleanResult;
}

export function shouldHideZeroBytes(groupId: string): boolean {
  return (
    groupId === "windows" ||
    groupId === "browsers" ||
    groupId === "apps" ||
    groupId.startsWith("wsl:")
  );
}

function getGroupIcon(groupId: string) {
  if (groupId === "windows") return Window20Regular;
  if (groupId === "browsers") return Globe20Regular;
  if (groupId === "apps") return Apps20Regular;
  if (groupId === "wsl" || groupId.startsWith("wsl:")) return Server20Regular;
  if (groupId === "dev") return Code20Regular;
  if (groupId === "caches") return Archive20Regular;
  if (groupId === "docker") return Cube20Regular;
  if (groupId === "custom") return Folder20Regular;
  if (groupId === "vmdisks") return HardDrive20Regular;
  return Folder20Regular;
}

function showInlineLocation(groupId: string): boolean {
  return groupId === "dev" || groupId === "custom" || groupId === "vmdisks";
}

const useStyles = makeStyles({
  section: {
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke2,
    ":last-child": {
      borderBottomStyle: "none",
    },
  },
  groupRow: {
    display: "flex",
    alignItems: "center",
    minHeight: "44px",
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    columnGap: tokens.spacingHorizontalXS,
  },
  groupCheckbox: {
    flexShrink: 0,
    display: "flex",
    alignItems: "center",
  },
  groupExpandButton: {
    flex: 1,
    minWidth: 0,
    minHeight: "44px",
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalS,
    paddingTop: tokens.spacingVerticalXS,
    paddingBottom: tokens.spacingVerticalXS,
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    borderRadius: tokens.borderRadiusMedium,
    backgroundColor: "transparent",
    ...shorthands.border(0, "none", "transparent"),
    color: tokens.colorNeutralForeground1,
    fontFamily: "inherit",
    fontSize: "inherit",
    textAlign: "left",
    cursor: "pointer",
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
    ":active": {
      backgroundColor: tokens.colorSubtleBackgroundPressed,
    },
    ":focus-visible": {
      outlineStyle: "solid",
      outlineWidth: "2px",
      outlineColor: tokens.colorStrokeFocus2,
      outlineOffset: "-2px",
    },
  },
  groupExpandStatic: {
    // Stands in for the missing checkbox so the icon lines up with the other rows.
    marginLeft: "36px",
    flex: 1,
    minWidth: 0,
    minHeight: "44px",
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalS,
    paddingTop: tokens.spacingVerticalXS,
    paddingBottom: tokens.spacingVerticalXS,
    paddingLeft: tokens.spacingHorizontalS,
    paddingRight: tokens.spacingHorizontalS,
    color: tokens.colorNeutralForeground1,
  },
  groupIcon: {
    flexShrink: 0,
    color: tokens.colorNeutralForeground2,
    display: "inline-flex",
  },
  groupTitle: {
    ...typographyStyles.body1Strong,
    color: tokens.colorNeutralForeground1,
    flex: 1,
    minWidth: 0,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  groupMeta: {
    ...typographyStyles.caption1Strong,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground2,
    flexShrink: 0,
    display: "inline-flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalXS,
    whiteSpace: "nowrap",
  },
  chevron: {
    flexShrink: 0,
    color: tokens.colorNeutralForeground3,
    transitionProperty: "transform",
    transitionDuration: tokens.durationFaster,
    transitionTimingFunction: tokens.curveEasyEase,
    "@media (prefers-reduced-motion: reduce)": {
      transitionDuration: "0ms",
    },
  },
  chevronExpanded: {
    transform: "rotate(90deg)",
  },
  addMenuButton: {
    flexShrink: 0,
  },
  pickErrorWrap: {
    paddingLeft: tokens.spacingHorizontalM,
    paddingRight: tokens.spacingHorizontalM,
    paddingBottom: tokens.spacingVerticalS,
  },
  itemList: {
    borderTopWidth: tokens.strokeWidthThin,
    borderTopStyle: "solid",
    borderTopColor: tokens.colorNeutralStroke3,
  },
  itemRow: {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    columnGap: tokens.spacingHorizontalM,
    minHeight: "32px",
    paddingTop: tokens.spacingVerticalXXS,
    paddingBottom: tokens.spacingVerticalXXS,
    paddingLeft: "68px",
    paddingRight: tokens.spacingHorizontalL,
    borderBottomWidth: tokens.strokeWidthThin,
    borderBottomStyle: "solid",
    borderBottomColor: tokens.colorNeutralStroke3,
    ":last-child": {
      borderBottomStyle: "none",
    },
    ":hover": {
      backgroundColor: tokens.colorSubtleBackgroundHover,
    },
  },
  itemRowMultiline: {
    alignItems: "flex-start",
    paddingTop: tokens.spacingVerticalXS,
    paddingBottom: tokens.spacingVerticalXS,
  },
  tooltipTarget: {
    display: "flex",
    width: "fit-content",
    maxWidth: "100%",
    minWidth: 0,
  },
  tooltip: {
    whiteSpace: "pre-line",
    overflowWrap: "anywhere",
  },
  itemMain: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalXS,
    minWidth: 0,
    flex: 1,
  },
  itemMainMultiline: {
    alignItems: "flex-start",
  },
  itemCheckboxWrap: {
    minWidth: 0,
    flex: 1,
    display: "flex",
    flexDirection: "column",
  },
  itemCheckbox: {
    minWidth: 0,
    maxWidth: "100%",
  },
  itemCheckboxLabel: {
    minWidth: 0,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
    ...typographyStyles.body1,
  },
  itemCaptions: {
    paddingLeft: "36px",
    display: "flex",
    flexDirection: "column",
    minWidth: 0,
  },
  itemCaption: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground3,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  itemNoteInline: {
    ...typographyStyles.caption1,
    color: tokens.colorNeutralForeground2,
    overflow: "hidden",
    textOverflow: "ellipsis",
    whiteSpace: "nowrap",
  },
  shieldIcon: {
    flexShrink: 0,
    color: tokens.colorNeutralForeground3,
    display: "inline-flex",
    alignItems: "center",
  },
  itemSide: {
    display: "flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalXS,
    flexShrink: 0,
  },
  itemSizeCol: {
    display: "flex",
    flexDirection: "column",
    alignItems: "flex-end",
  },
  itemSize: {
    ...typographyStyles.caption1Strong,
    fontVariantNumeric: "tabular-nums",
    color: tokens.colorNeutralForeground2,
    display: "inline-flex",
    alignItems: "center",
    columnGap: tokens.spacingHorizontalXS,
    whiteSpace: "nowrap",
  },
  statusOk: {
    color: tokens.colorStatusSuccessForeground1,
  },
  statusErr: {
    color: tokens.colorStatusDangerForeground1,
    maxWidth: "260px",
    whiteSpace: "normal",
    textAlign: "right",
  },
  itemSkipped: {
    ...typographyStyles.caption2,
    color: tokens.colorNeutralForeground3,
    whiteSpace: "nowrap",
  },
  showMoreRow: {
    paddingTop: tokens.spacingVerticalXXS,
    paddingBottom: tokens.spacingVerticalXS,
    paddingLeft: "68px",
    paddingRight: tokens.spacingHorizontalM,
    borderTopWidth: tokens.strokeWidthThin,
    borderTopStyle: "solid",
    borderTopColor: tokens.colorNeutralStroke3,
  },
});

export interface CategoryListProps {
  groups: Group[];
  admin: boolean;
  busy: boolean;
  selectedIds: Set<string>;
  expandedGroups: Set<string>;
  showAllGroups: Set<string>;
  itemState: Map<string, ItemProgress>;
  pickError: string | null;
  onToggleGroup: (groupId: string) => void;
  onToggleShowAll: (groupId: string) => void;
  onToggleItem: (itemId: string, checked: boolean) => void;
  onToggleGroupSelection: (selectableIds: string[]) => void;
  onAddCustom: (kind: "folder" | "file") => void;
  onRemoveCustom: (location: string) => void;
}

export function CategoryList({
  groups,
  admin,
  busy,
  selectedIds,
  expandedGroups,
  showAllGroups,
  itemState,
  pickError,
  onToggleGroup,
  onToggleShowAll,
  onToggleItem,
  onToggleGroupSelection,
  onAddCustom,
  onRemoveCustom,
}: CategoryListProps) {
  const styles = useStyles();

  return (
    <>
      {groups.map((group) => {
        const isCustom = group.id === "custom";
        const Icon = getGroupIcon(group.id);
        const selectable = group.items.filter((it) => !it.needsAdmin || admin);
        const checkedCount = selectable.filter((it) =>
          selectedIds.has(it.id)
        ).length;
        const groupChecked: boolean | "mixed" =
          selectable.length === 0 || checkedCount === 0
            ? false
            : checkedCount === selectable.length
              ? true
              : "mixed";
        const groupTotal = group.items.reduce((s, it) => s + it.bytes, 0);
        const groupHasUnknown = group.items.some((it) => it.sizeUnknown);

        let anyCleaning = false;
        let freedCount = 0;
        let freedSum = 0;
        for (const it of group.items) {
          const st = itemState.get(it.id);
          if (st?.status === "cleaning") {
            anyCleaning = true;
          } else if (st?.status === "done" && st.result && !st.result.error) {
            freedCount += 1;
            freedSum += st.result.freedBytes;
          }
        }
        const freedTotal = !anyCleaning && freedCount > 0 ? freedSum : null;

        const expanded = expandedGroups.has(group.id);
        const showAll = showAllGroups.has(group.id);
        const hasMore = group.items.length > SHOW_MORE_LIMIT;
        // A failed item is always listed, even past the limit.
        const visibleItems =
          hasMore && !showAll
            ? group.items.filter(
                (it, i) =>
                  i < SHOW_MORE_LIMIT || itemState.get(it.id)?.result?.error
              )
            : group.items;
        const panelId = `cleaner-group-${group.id.replace(/[^a-zA-Z0-9_-]/g, "-")}`;
        const inlineLoc = showInlineLocation(group.id);
        const inlineNote = group.id === "vmdisks";

        return (
          <section key={group.id} className={styles.section}>
            <div className={styles.groupRow}>
              {group.items.length > 0 && (
                <div className={styles.groupCheckbox}>
                  <Checkbox
                    aria-label={`Select all in ${group.title}`}
                    checked={groupChecked}
                    disabled={selectable.length === 0 || busy}
                    onChange={() =>
                      onToggleGroupSelection(selectable.map((it) => it.id))
                    }
                  />
                </div>
              )}

              {group.items.length === 0 ? (
                <div className={styles.groupExpandStatic}>
                  <span className={styles.groupIcon} aria-hidden="true">
                    <Icon />
                  </span>
                  <span className={styles.groupTitle}>{group.title}</span>
                </div>
              ) : (
                <button
                  type="button"
                  className={styles.groupExpandButton}
                  aria-expanded={expanded}
                  aria-controls={panelId}
                  onClick={() => onToggleGroup(group.id)}
                >
                  <span className={styles.groupIcon} aria-hidden="true">
                    <Icon />
                  </span>
                  <span className={styles.groupTitle}>{group.title}</span>
                  <span className={styles.groupMeta}>
                    {anyCleaning ? (
                      <Spinner size="tiny" />
                    ) : freedTotal !== null ? (
                      <span className={styles.statusOk}>
                        Freed {formatBytes(freedTotal)}
                      </span>
                    ) : groupTotal === 0 && groupHasUnknown ? (
                      "Size unknown"
                    ) : (
                      formatBytes(groupTotal)
                    )}
                  </span>
                  <ChevronRight16Regular
                    aria-hidden="true"
                    className={mergeClasses(
                      styles.chevron,
                      expanded && styles.chevronExpanded
                    )}
                  />
                </button>
              )}

              {isCustom && (
                <Menu>
                  <MenuTrigger disableButtonEnhancement>
                    <MenuButton
                      size="small"
                      appearance="subtle"
                      icon={<Add16Regular />}
                      disabled={busy}
                      className={styles.addMenuButton}
                    >
                      Add
                    </MenuButton>
                  </MenuTrigger>
                  <MenuPopover>
                    <MenuList>
                      <MenuItem onClick={() => onAddCustom("folder")}>
                        Folder
                      </MenuItem>
                      <MenuItem onClick={() => onAddCustom("file")}>
                        File
                      </MenuItem>
                    </MenuList>
                  </MenuPopover>
                </Menu>
              )}
            </div>

            {isCustom && pickError && (
              <div className={styles.pickErrorWrap}>
                <MessageBar intent="error">
                  <MessageBarBody>{pickError}</MessageBarBody>
                </MessageBar>
              </div>
            )}

            {group.items.length > 0 && expanded && (
              <div id={panelId} className={styles.itemList}>
                {visibleItems.map((item: Item) => {
                  const needsAdmin = item.needsAdmin && !admin;
                  const canSelect = !needsAdmin;
                  const st = itemState.get(item.id);
                  const tooltipParts: string[] = [];
                  if (item.location) tooltipParts.push(item.location);
                  if (item.note) tooltipParts.push(item.note);
                  const tooltipText = tooltipParts.join("\n");
                  const hasCaption =
                    (inlineLoc && !!item.location) ||
                    (inlineNote && !!item.note);

                  const checkbox = (
                    <Checkbox
                      className={styles.itemCheckbox}
                      label={{
                        className: styles.itemCheckboxLabel,
                        children: item.title,
                      }}
                      aria-description={tooltipText || undefined}
                      checked={canSelect && selectedIds.has(item.id)}
                      disabled={!canSelect || busy}
                      onChange={(_ev, data) =>
                        onToggleItem(item.id, Boolean(data.checked))
                      }
                    />
                  );

                  return (
                    <div
                      key={item.id}
                      className={mergeClasses(
                        styles.itemRow,
                        hasCaption && styles.itemRowMultiline
                      )}
                    >
                      <div
                        className={mergeClasses(
                          styles.itemMain,
                          hasCaption && styles.itemMainMultiline
                        )}
                      >
                        <div className={styles.itemCheckboxWrap}>
                          {tooltipText ? (
                            // On a wrapper: Checkbox would anchor the tooltip to its
                            // box only, and a disabled one would never open it.
                            <Tooltip
                              content={{
                                className: styles.tooltip,
                                children: tooltipText,
                              }}
                              relationship="inaccessible"
                              positioning="after"
                            >
                              <div className={styles.tooltipTarget}>
                                {checkbox}
                              </div>
                            </Tooltip>
                          ) : (
                            checkbox
                          )}

                          {hasCaption && (
                            <div className={styles.itemCaptions}>
                              {inlineLoc && item.location && (
                                <span
                                  className={styles.itemCaption}
                                  title={item.location}
                                >
                                  {item.location}
                                </span>
                              )}
                              {inlineNote && item.note && (
                                <span
                                  className={styles.itemNoteInline}
                                  title={item.note}
                                >
                                  {item.note}
                                </span>
                              )}
                            </div>
                          )}
                        </div>

                        {needsAdmin && (
                          <Tooltip
                            content="Needs administrator"
                            relationship="label"
                          >
                            <span
                              role="img"
                              aria-label="Needs administrator"
                              className={styles.shieldIcon}
                            >
                              <Shield16Regular />
                            </span>
                          </Tooltip>
                        )}
                      </div>

                      <div className={styles.itemSide}>
                        <div className={styles.itemSizeCol}>
                          {!st ? (
                            <span className={styles.itemSize}>
                              {item.sizeUnknown
                                ? "Size unknown"
                                : formatBytes(item.bytes)}
                            </span>
                          ) : st.status === "cleaning" ? (
                            <span className={styles.itemSize}>
                              <Spinner size="tiny" /> Cleaning
                            </span>
                          ) : st.result?.error ? (
                            <span
                              className={mergeClasses(
                                styles.itemSize,
                                styles.statusErr
                              )}
                            >
                              {st.result.error}
                            </span>
                          ) : (
                            <>
                              <span
                                className={mergeClasses(
                                  styles.itemSize,
                                  styles.statusOk
                                )}
                              >
                                Freed {formatBytes(st.result?.freedBytes ?? 0)}
                              </span>
                              {(st.result?.skipped ?? 0) > 0 && (
                                <span className={styles.itemSkipped}>
                                  {st.result!.skipped}{" "}
                                  {st.result!.skipped === 1
                                    ? "file in use was skipped"
                                    : "files in use were skipped"}
                                </span>
                              )}
                            </>
                          )}
                        </div>

                        {isCustom && (
                          <Tooltip
                            content={`Remove ${item.location}`}
                            relationship="label"
                          >
                            <Button
                              size="small"
                              appearance="transparent"
                              icon={<Dismiss12Regular />}
                              disabled={busy}
                              aria-label={`Remove ${item.location}`}
                              onClick={() => onRemoveCustom(item.location)}
                            />
                          </Tooltip>
                        )}
                      </div>
                    </div>
                  );
                })}

                {(visibleItems.length < group.items.length ||
                  (hasMore && showAll)) && (
                  <div className={styles.showMoreRow}>
                    <Button
                      size="small"
                      appearance="subtle"
                      onClick={() => onToggleShowAll(group.id)}
                    >
                      {showAll
                        ? "Show fewer"
                        : `Show ${group.items.length - visibleItems.length} more`}
                    </Button>
                  </div>
                )}
              </div>
            )}
          </section>
        );
      })}
    </>
  );
}
