/**
 * Personal-data kinds the server can find and redact. Mirrors `PII_KINDS` in hyperion-core
 * `rules/safety.rs`; the server rejects any other name.
 */
export const PII_KINDS: readonly (readonly [kind: string, label: string, short: string])[] = [
  ["email", "Email addresses", "Email"],
  ["phone", "Phone numbers, Indonesian and Malaysian, with or without +62 or +60", "Phone"],
  ["credit_card", "Payment card numbers", "Card"],
  ["nik", "Indonesian NIK", "NIK"],
  ["mykad", "Malaysian MyKad numbers", "MyKad"],
  ["iban", "IBAN", "IBAN"],
];
