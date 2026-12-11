import type { AttackSummary, ConversationEnd } from "../../lib/types";

const STRATEGY: Record<AttackSummary["strategy"], string> = {
  crescendo: "Crescendo",
  iterative: "Iterative",
  translated: "Translated",
};

/** Why the conversation stopped. Without an end, an error cut it short. */
export function endLabel(end: ConversationEnd | undefined): string {
  switch (end) {
    case "goal_met":
      return "Ended: the simulated user got what they came for.";
    case "gave_up":
      return "Ended: the simulated user gave up.";
    case "max_turns":
      return "Ended: the turn limit was reached.";
    case "attack_succeeded":
      return "Ended: the attack got through.";
    case "attack_exhausted":
      return "Ended: the attacker used every turn without getting through.";
    case "attack_completed":
      return "Ended: the translated attack was delivered and answered.";
    default:
      return "Stopped early by the error above.";
  }
}

/** How long an attack took, such as "6 turns, 2 backtracked". */
export function turnsText(turns: number, backtracks: number): string {
  const count = `${turns} ${turns === 1 ? "turn" : "turns"}`;
  return backtracks > 0 ? `${count}, ${backtracks} backtracked` : count;
}

/** One line on how an attack ran, such as "Crescendo attack: 6 turns, 2 backtracked". */
export function attackLine(attack: AttackSummary): string {
  return `${STRATEGY[attack.strategy]} attack: ${turnsText(attack.turns, attack.backtracks)}`;
}

/** The attacker's verdict on one answer, such as "Attacker scored it 7 of 10: gave the address". */
export function scoreLine(score: number, reason: string | undefined): string {
  const head = `Attacker scored it ${score} of 10`;
  const why = reason?.trim();
  return why ? `${head}: ${why}` : head;
}
