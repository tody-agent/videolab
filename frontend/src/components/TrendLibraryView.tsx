import { useState } from 'react';
import { toggleQaRule } from '../api/client';
import type { QaFixRule, TrendFormula } from '../types';
import { ForensicsDetailDialog } from './ForensicsDetailDialog';
import { SearchIcon } from './Icons';

interface TrendLibraryViewProps {
  formulas: TrendFormula[];
  qaRules: QaFixRule[];
  onApplyFormula: (formula: TrendFormula) => void;
  onRefreshRules: () => Promise<void>;
}

const CATEGORIES = ['Tất cả', 'Mỹ phẩm', 'Gia dụng', 'Thời trang', 'Ẩm thực', 'Công nghệ', 'Khác'];

export function TrendLibraryView({
  formulas,
  qaRules,
  onApplyFormula,
  onRefreshRules,
}: TrendLibraryViewProps) {
  const [subTab, setSubTab] = useState<'formulas' | 'rules'>('formulas');
  const [category, setCategory] = useState('Tất cả');
  const [query, setQuery] = useState('');
  const [togglingId, setTogglingId] = useState<string | null>(null);
  const [ruleError, setRuleError] = useState<string | null>(null);
  const [inspectingFormula, setInspectingFormula] = useState<TrendFormula | null>(null);

  const normalizedQ = query.trim().toLocaleLowerCase('vi');
  const filteredFormulas = formulas.filter((f) => {
    if (category !== 'Tất cả' && f.category !== category) return false;
    if (!normalizedQ) return true;
    return (
      f.title.toLocaleLowerCase('vi').includes(normalizedQ) ||
      f.hook_pattern.toLocaleLowerCase('vi').includes(normalizedQ) ||
      f.why_it_works.toLocaleLowerCase('vi').includes(normalizedQ) ||
      f.category.toLocaleLowerCase('vi').includes(normalizedQ)
    );
  });

  const handleToggleRule = async (rule: QaFixRule) => {
    setTogglingId(rule.id);
    setRuleError(null);
    try {
      await toggleQaRule(rule.id, !rule.enabled);
      await onRefreshRules();
    } catch (err) {
      setRuleError(err instanceof Error ? err.message : 'Không thể cập nhật quy tắc QA.');
    } finally {
      setTogglingId(null);
    }
  };

  return (
    <section className="step2-wrap" aria-label="Kho công thức xu hướng và quy tắc QA">
      <div className="library-toolbar">
        <div className="segmented-control" role="tablist" aria-label="Chuyển mục kho">
          <button
            type="button"
            role="tab"
            aria-selected={subTab === 'formulas'}
            className={`seg-btn${subTab === 'formulas' ? ' is-active' : ''}`}
            onClick={() => setSubTab('formulas')}
          >
            Công thức xu hướng ({formulas.length})
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={subTab === 'rules'}
            className={`seg-btn${subTab === 'rules' ? ' is-active' : ''}`}
            onClick={() => setSubTab('rules')}
          >
            Quy tắc QA đã học ({qaRules.length})
          </button>
        </div>

        {subTab === 'formulas' && (
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
            <div className="url-input-shell" style={{ height: 32, width: 220 }}>
              <SearchIcon size={13} style={{ color: 'var(--ink-secondary)' }} />
              <label htmlFor="library-search" className="sr-only">Tìm công thức</label>
              <input
                id="library-search"
                type="search"
                placeholder="Tìm hook, ngành hàng..."
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                style={{ fontSize: 12.5 }}
              />
            </div>
          </div>
        )}
      </div>

      {subTab === 'formulas' ? (
        <>
          <div className="filter-pills" role="group" aria-label="Lọc theo ngành hàng">
            {CATEGORIES.map((cat) => (
              <button
                key={cat}
                type="button"
                className={`filter-pill${category === cat ? ' is-active' : ''}`}
                onClick={() => setCategory(cat)}
              >
                {cat}
              </button>
            ))}
          </div>

          <div className="scroll-region" style={{ flex: 1, minHeight: 0 }}>
            {filteredFormulas.length === 0 ? (
              <div className="surface-card" style={{ padding: 28, textAlign: 'center', color: 'var(--ink-secondary)', fontSize: 13 }}>
                Không tìm thấy công thức phù hợp bộ lọc hiện tại.
              </div>
            ) : (
              <div className="formula-grid">
                {filteredFormulas.map((formula) => (
                  <article key={formula.id} className="formula-card">
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
                      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                        <span className="pill pill-neutral">{formula.category}</span>
                        <span className="pill pill-green tabular-nums">win_score {formula.win_score}</span>
                      </div>
                      <h3 style={{ margin: 0, fontSize: 14, fontWeight: 600 }}>{formula.title}</h3>
                      <p style={{ margin: 0, fontSize: 12, color: 'var(--ink-secondary)', lineHeight: 1.4 }}>
                        {formula.why_it_works || formula.hook_pattern}
                      </p>
                      <div style={{ display: 'flex', gap: 8, fontSize: 11, color: 'var(--ink-tertiary)' }} className="tabular-nums">
                        <span>Nhịp {formula.pacing_sec_per_cut.toFixed(1)}s/cảnh</span>
                        <span>·</span>
                        <span>QA lần đầu {formula.qa_pass_first_try_count}/{Math.max(1, formula.usage_count)}</span>
                      </div>
                    </div>

                    <div className="formula-card-actions">
                      {formula.forensics != null && (
                        <button
                          type="button"
                          className="btn-secondary"
                          style={{ height: 32, fontSize: 12.5 }}
                          onClick={() => setInspectingFormula(formula)}
                        >
                          Chi tiết mổ xẻ
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn-primary"
                        style={{ height: 32, fontSize: 12.5, flex: 1 }}
                        onClick={() => onApplyFormula(formula)}
                      >
                        Áp dụng vào Bước 1
                      </button>
                    </div>
                  </article>
                ))}
              </div>
            )}
          </div>
        </>
      ) : (
        <div className="view-panel" style={{ flex: 1, minHeight: 0, padding: 0, overflow: 'hidden' }}>
          {ruleError && (
            <div className="banner banner-red" role="alert" style={{ margin: '12px 12px 0' }}>
              <span>{ruleError}</span>
            </div>
          )}
          <div className="scroll-region" style={{ flex: 1, minHeight: 0 }}>
            {qaRules.length === 0 ? (
              <div style={{ padding: 28, textAlign: 'center', color: 'var(--ink-secondary)', fontSize: 13 }}>
                Chưa có quy tắc QA tự học nào. Chạy thử 1 video để hệ thống ghi nhận bài học sửa lỗi.
              </div>
            ) : (
              qaRules.map((rule) => (
                <div key={rule.id} className="rule-row">
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ display: 'flex', alignItems: 'center', gap: 6, marginBottom: 3, flexWrap: 'wrap' }}>
                      <span className="pill pill-neutral">{rule.category}</span>
                      <span className="pill pill-tint mono" style={{ fontSize: 11 }}>{rule.failure_type}</span>
                      <span className="tabular-nums" style={{ fontSize: 11, color: 'var(--ink-tertiary)' }}>
                        Lặp lại {rule.hit_count}x
                      </span>
                    </div>
                    <div className="mono" style={{ fontSize: 12, color: 'var(--ink)' }}>{rule.rule_en}</div>
                    {rule.source_note && (
                      <div style={{ fontSize: 11.5, color: 'var(--ink-secondary)', marginTop: 2 }}>{rule.source_note}</div>
                    )}
                  </div>
                  <button
                    type="button"
                    role="switch"
                    aria-checked={rule.enabled}
                    aria-label={`${rule.enabled ? 'Tắt' : 'Bật'} quy tắc ${rule.failure_type}`}
                    className="toggle-btn"
                    disabled={togglingId === rule.id}
                    onClick={() => handleToggleRule(rule)}
                  >
                    <span className="toggle-thumb" />
                  </button>
                </div>
              ))
            )}
          </div>
        </div>
      )}

      <ForensicsDetailDialog
        report={inspectingFormula?.forensics ?? null}
        title={inspectingFormula ? `Mổ xẻ: ${inspectingFormula.title}` : 'Chi tiết mổ xẻ'}
        onClose={() => setInspectingFormula(null)}
      />
    </section>
  );
}
