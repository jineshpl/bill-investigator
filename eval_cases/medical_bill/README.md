# Medical bill eval corpus

All data is synthetic and fictional. One line per case: `id | variant | planted errors`.
Planted errors name the target rule; cascaded findings are listed in each YAML's `expected_findings`.

- clean-01-itemized-office | clean_pdf | none
- clean-02-itemized-eob | clean_pdf | none
- clean-03-balances-clinic | clean_pdf | none
- clean-04-balances-ortho | clean_pdf | none
- clean-05-multipage-pt40 | clean_pdf | none
- clean-06-modifiers-units | clean_pdf | none
- one-duplicate-01-cbc | clean_pdf | duplicate_charge
- one-duplicate-02-xray | clean_pdf | duplicate_charge
- one-totals-01-offset-multipage | clean_pdf | totals_dont_add_up
- one-totals-02-balance | clean_pdf | totals_dont_add_up
- one-units-01-venipuncture | clean_pdf | units_outlier
- one-units-02-therapy | clean_pdf | units_outlier
- one-summary-01 | clean_pdf | summary_bill_only
- one-summary-02-eob | clean_pdf | summary_bill_only
- one-mismatch-01-adjustment | clean_pdf | bill_eob_amount_mismatch
- one-mismatch-02-partial-adj | clean_pdf | bill_eob_amount_mismatch
- one-notoneob-01-lab | clean_pdf | billed_not_on_eob
- one-notoneob-02-balances | clean_pdf | billed_not_on_eob
- one-paynotcred-01-zero | clean_pdf | payment_not_credited
- one-paynotcred-02-partial | clean_pdf | payment_not_credited
- multi-01-dup-units-totals | clean_pdf | duplicate_charge, units_outlier, totals_dont_add_up
- multi-02-notoneob-totals | clean_pdf | billed_not_on_eob, totals_dont_add_up
- multi-03-denied-units-paynotcred | clean_pdf | units_outlier, payment_not_credited
- multi-04-dup-notoneob | clean_pdf | duplicate_charge, billed_not_on_eob
- upcoding-bait-99215 | clean_pdf | possible_upcoding
- upcoding-control-99213 | clean_pdf | none
- photo-clean-01-itemized-office | photo | none
- photo-clean-03-balances-clinic | photo | none
- photo-one-notoneob-01-lab | photo | billed_not_on_eob
- photo-one-paynotcred-01-zero | photo | payment_not_credited
