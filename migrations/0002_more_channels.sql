-- Fan channels, active or not. Handles are lowercase, as the extension compares them.
INSERT INTO channels (id, handle, name) VALUES
    ('UCmATWGxYOZPKh5rFYjAltrw', '@dragonaire', 'Dragonaire'),
    ('UCIQqnNggjzmAM_RHwwH-IaA', '@imstillxqc', 'ImStillxQc'),
    ('UCvZ0aT-WyheTc8aq2S0NH5A', '@reactarchive', 'React Archive'),
    ('UCZK1mWfLEStvewKGIdtmUuw', '@juicerdaily1078', 'Juicer Daily'),
    ('UCGmOuk25_FgwkH2HRAJIfqQ', '@xqc_clips', 'xQc Clips'),
    ('UCTBGvu3A26jOpQ-knB-Kx4Q', '@xqcclips9510', 'xQc Clips'),
    ('UC1vuc015_ggtAHKG1YwQRDQ', '@xqcvodsandgames', 'xQc Vods & Games'),
    ('UCbCbwTq291Mi3kKnGVaEq5Q', '@dailydoseofxqc6813', 'Daily Dose of xQc'),
    ('UCfbpKMLHn31pnhL04FvFUFQ', '@elpepegalino', 'El Pepegalino - xQc Clips'),
    ('UCSsvRiJr8IWOUsjLTwsDp0Q', '@dailyjuicerclips', 'Daily xQc Clips'),
    ('UC4poBQZEmtXab6AyO00U1gA', '@juicerhighlights', 'Juicer Highlights'),
    ('UC-8Hk-su27jAQ5ta4Rc1O0g', '@juicers8617', 'Juicers'),
    ('UCtV1s0lJC7LXR79JXFJXQcw', '@juicerreact9865', 'Juicer React')
ON CONFLICT DO NOTHING;
