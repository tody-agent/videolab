use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

const EMBEDDED_POLICY_YAML: &str = include_str!("../../policies/tiktok_shop_vn.yaml");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PolicyViolation {
    pub rule_id: String,
    pub category: String,
    pub severity: String,
    pub matched_text: String,
    pub reason_vi: String,
    pub replacement_vi: String,
}

#[derive(Debug, Clone)]
pub struct PolicyRule {
    pub id: String,
    pub category: String,
    pub severity: String,
    pub patterns: Vec<String>,
    pub compiled: Vec<Regex>,
    pub phrases: Vec<String>,
    pub reason_vi: String,
    pub replacement_vi: String,
}

#[derive(Debug, Deserialize)]
struct RawPolicyFile {
    #[serde(default)]
    rules: Vec<RawRuleItem>,
}

#[derive(Debug, Deserialize)]
struct RawRuleItem {
    #[serde(default)]
    id: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    severity: String,
    #[serde(default)]
    patterns: Vec<String>,
    #[serde(default)]
    phrases: Vec<String>,
    #[serde(default)]
    reason_vi: String,
    #[serde(default)]
    replacement_vi: String,
}

fn compile_rules_from_yaml(yaml_str: &str) -> Result<Vec<PolicyRule>, String> {
    let raw: RawPolicyFile =
        serde_yaml::from_str(yaml_str).map_err(|e| format!("Invalid policy YAML: {e}"))?;
    let mut out = Vec::with_capacity(raw.rules.len());
    for item in raw.rules {
        let patterns: Vec<String> = item
            .patterns
            .into_iter()
            .filter(|p| !p.trim().is_empty())
            .collect();
        let mut compiled = Vec::with_capacity(patterns.len());
        for pat in &patterns {
            let re = RegexBuilder::new(pat)
                .case_insensitive(true)
                .unicode(true)
                .build()
                .map_err(|e| format!("Invalid regex pattern '{pat}': {e}"))?;
            compiled.push(re);
        }
        out.push(PolicyRule {
            id: item.id,
            category: if item.category.is_empty() {
                "policy".to_string()
            } else {
                item.category
            },
            severity: if item.severity == "warning" {
                "warning".to_string()
            } else {
                "hard".to_string()
            },
            patterns,
            compiled,
            phrases: item
                .phrases
                .into_iter()
                .filter(|p| !p.trim().is_empty())
                .collect(),
            reason_vi: item.reason_vi,
            replacement_vi: item.replacement_vi,
        });
    }
    Ok(out)
}

pub fn default_policy_rules() -> &'static [PolicyRule] {
    static RULES: OnceLock<Vec<PolicyRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        compile_rules_from_yaml(EMBEDDED_POLICY_YAML)
            .expect("Embedded tiktok_shop_vn.yaml must compile cleanly")
    })
}

pub fn load_policy_rules(policy_path: Option<&Path>) -> Result<Vec<PolicyRule>, String> {
    match policy_path {
        None => Ok(default_policy_rules().to_vec()),
        Some(path) => {
            let yaml_str = fs::read_to_string(path)
                .map_err(|e| format!("Policy YAML file not found ({}): {e}", path.display()))?;
            compile_rules_from_yaml(&yaml_str)
        }
    }
}

pub fn check_text_policy(text: &str, policy_path: Option<&Path>) -> Vec<PolicyViolation> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let owned_rules;
    let rules: &[PolicyRule] = match policy_path {
        None => default_policy_rules(),
        Some(p) => {
            owned_rules = match load_policy_rules(Some(p)) {
                Ok(r) => r,
                Err(_) => return Vec::new(),
            };
            &owned_rules
        }
    };

    let mut violations = Vec::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();

    for rule in rules {
        for re in &rule.compiled {
            for m in re.find_iter(text) {
                let matched = m.as_str().trim();
                if matched.is_empty() {
                    continue;
                }
                let dedupe_key = (rule.category.clone(), matched.to_lowercase());
                if seen.insert(dedupe_key) {
                    violations.push(PolicyViolation {
                        rule_id: rule.id.clone(),
                        category: rule.category.clone(),
                        severity: rule.severity.clone(),
                        matched_text: matched.to_string(),
                        reason_vi: rule.reason_vi.clone(),
                        replacement_vi: rule.replacement_vi.clone(),
                    });
                }
            }
        }
    }
    violations
}

fn cleanup_vi_text(text: &str) -> String {
    static DUP_PUNCT: OnceLock<Regex> = OnceLock::new();
    static PUNCT_SPACE: OnceLock<Regex> = OnceLock::new();
    static MULTISPACE: OnceLock<Regex> = OnceLock::new();
    static LEADING_PUNCT: OnceLock<Regex> = OnceLock::new();

    let dup_re = DUP_PUNCT.get_or_init(|| Regex::new(r"([,;]){2,}").unwrap());
    let ps_re = PUNCT_SPACE.get_or_init(|| Regex::new(r"\s+([,.;:!?])").unwrap());
    let ms_re = MULTISPACE.get_or_init(|| Regex::new(r"\s{2,}").unwrap());
    let lp_re = LEADING_PUNCT.get_or_init(|| Regex::new(r"^[,;:\s]+").unwrap());

    let s1 = dup_re.replace_all(text, "$1");
    let s2 = ps_re.replace_all(&s1, "$1");
    let s3 = ms_re.replace_all(&s2, " ");
    let trimmed = s3.trim();
    lp_re.replace(trimmed, "").into_owned()
}

pub fn sanitize_text_deterministic(text: &str, policy_path: Option<&Path>) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    let owned_rules;
    let rules: &[PolicyRule] = match policy_path {
        None => default_policy_rules(),
        Some(p) => {
            owned_rules = match load_policy_rules(Some(p)) {
                Ok(r) => r,
                Err(_) => return text.trim().to_string(),
            };
            &owned_rules
        }
    };

    let mut result = text.to_string();

    for _ in 0..3 {
        let mut spans: Vec<(usize, usize, String)> = Vec::new();
        for rule in rules {
            let rep = if rule.replacement_vi.trim().is_empty() {
                "phù hợp trải nghiệm cá nhân".to_string()
            } else {
                rule.replacement_vi.trim().to_string()
            };
            for re in &rule.compiled {
                for m in re.find_iter(&result) {
                    if m.end() > m.start() {
                        spans.push((m.start(), m.end(), rep.clone()));
                    }
                }
            }
        }
        if spans.is_empty() {
            break;
        }

        // Longest span first, then earliest byte index.
        spans.sort_by(|a, b| {
            let len_a = a.1 - a.0;
            let len_b = b.1 - b.0;
            len_b.cmp(&len_a).then_with(|| a.0.cmp(&b.0))
        });

        let mut chosen: Vec<(usize, usize, String)> = Vec::new();
        for (start, end, rep) in spans {
            let overlaps = chosen
                .iter()
                .any(|(cs, ce, _)| !(end <= *cs || start >= *ce));
            if !overlaps {
                chosen.push((start, end, rep));
            }
        }

        chosen.sort_by(|a, b| b.0.cmp(&a.0));
        for (start, end, rep) in chosen {
            result.replace_range(start..end, &rep);
        }
        result = cleanup_vi_text(&result);
    }

    // Collapse duplicated adjacent replacement clauses.
    for rule in rules {
        let rep = rule.replacement_vi.trim();
        if !rep.is_empty() {
            let escaped = regex::escape(rep);
            let pat = format!(r"({escaped})(?:\s*[,;]*\s*{escaped})+");
            if let Ok(dup_re) = RegexBuilder::new(&pat)
                .case_insensitive(true)
                .unicode(true)
                .build()
            {
                result = dup_re.replace_all(&result, rep).into_owned();
            }
        }
    }

    result = cleanup_vi_text(&result);
    if !result.is_empty() && !check_text_policy(&result, policy_path).is_empty() {
        for rule in rules {
            for re in &rule.compiled {
                result = re.replace_all(&result, "").into_owned();
            }
        }
        result = cleanup_vi_text(&result);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_embedded_rules_load_and_detect_hard_and_warning_violations() {
        let rules = default_policy_rules();
        assert!(rules.len() >= 6);

        let hits = check_text_policy(
            "Serum cam kết khỏi 100% sau 3 ngày, trị dứt điểm mụn! Inbox Zalo ngay, chỉ còn 2 suất!",
            None,
        );
        assert!(hits.iter().any(|h| h.category == "absolute_claim" && h.severity == "hard"));
        assert!(hits.iter().any(|h| h.category == "medical_claim" && h.severity == "hard"));
        assert!(hits.iter().any(|h| h.category == "off_platform_redirect" && h.severity == "hard"));
        assert!(hits.iter().any(|h| h.category == "fake_scarcity" && h.severity == "warning"));
    }

    #[test]
    fn test_sanitize_text_deterministic_eliminates_all_violations() {
        let dirty = "Sản phẩm này cam kết trắng sau 3 ngày, hiệu quả 100%, inbox qua Zalo 0901234567 hoặc mua chỗ khác toàn hàng giả!";
        let clean = sanitize_text_deterministic(dirty, None);
        assert!(!clean.is_empty());
        let remaining = check_text_policy(&clean, None);
        assert!(
            remaining.is_empty(),
            "Expected zero remaining policy violations in '{clean}', got {remaining:?}"
        );
    }
}
