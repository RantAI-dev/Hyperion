import type { ScimGroupRole } from "../../lib/types";

interface RoleChoice {
  /** The select's value; "" means the group sets no role. */
  value: ScimGroupRole | "";
  label: string;
  short: string;
}

const NONE: RoleChoice = { value: "", label: "Sets no role", short: "no role" };

export const ROLE_CHOICES: RoleChoice[] = [
  NONE,
  { value: "admin", label: "Admin: manages the organisation", short: "Admin" },
  { value: "member", label: "Member: can make changes", short: "Member" },
  { value: "viewer", label: "Viewer: can only read", short: "Viewer" },
];

export function roleChoiceOf(role: ScimGroupRole | null): RoleChoice {
  return ROLE_CHOICES.find((c) => c.value === (role ?? "")) ?? NONE;
}

/** The toast after a group's role changes. */
export function roleSavedText(group: string, role: ScimGroupRole | null): string {
  return role
    ? `${group} now grants ${roleChoiceOf(role).short}`
    : `${group} no longer grants a role`;
}
