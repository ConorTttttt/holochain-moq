# Browser video recovery verification

The approved Round 2 checkpoint, `45862e6e23d8919907efc93b0bdab779bada993d`, was published before the recovery merge. The merge at `09b5aa26ae3d00fa65aa07ba6a96a2d1832bb52c` incorporates integration HEAD `8ea413a5fc45ba866fa9d06308867713ee88c50b`, including recovery commit `9170d48516c8829e6fa342f2ebe676c94ff2c61a`. The conflict resolutions retain the redesigned page metadata, timing display, durable identity wiring, and player UI while taking the favicon and authenticated video socket recovery from integration.

`npm ci`, TypeScript checking, all 71 frontend tests, and the production build passed. The tests include the original 59 and 12 recovery cases. The only build warning was the existing bundle size warning.

The browser scripts can keep new captures outside the checkout by setting `QA_ARTIFACT_DIR`. `QA_SYNTHETIC_PROFILE=compact` selects the integration runner’s 320×180 synthetic test pattern in the disposable UI matrix. The cross-conductor runner was executed from the integration checkout at the parent SHA above and pointed at the merged UI. Test services ran on disposable conductors and loopback ports.

The two-conductor runs used Chrome for Testing 158.0.8127.18 and Playwright Firefox 159.0. Both passed 16 of 17 checks. After a forced video WebSocket close, each opened a replacement, received a keyframe and painted fresh AV1 frames on the same backend watch. Both passed refresh, watch-token isolation, simultaneous subscribers, broadcast removal, invite-only acceptance and refusal, verified follows, and the browser console check. The initial profile propagation check timed out in both runs. Session discovery and verified follows passed later.

The 1280×720 single-conductor stress check reopened the browser socket and still waited for a keyframe at its 20-second deadline. The 320×180 cross-conductor recovery checks passed. The repeatable stress check is available through `QA_RECOVERY_ONLY=1` when running the UI harness with a selected synthetic source.

- [Chromium live results and recovery counters](chromium-live.json)
- [Firefox live results and recovery counters](firefox-live.json)
- [Native 200% Chromium zoom](zoom-results.json)
- [Mobile AV1 capture](watch-390.png)
- [Desktop AV1 capture](watch-1440.png)

Headless Chromium recaptured all 66 viewport combinations and ran 22 axe checks. It found no document-level horizontal overflow, axe violations, or uncaught JavaScript errors in those states. The keyboard and motion checks, real identity isolation, playback, and broadcast stop passed. The single-conductor denial case reported `connection_failed` rather than `unauthorized` in both repeat runs. The two-conductor runs above confirmed typed admission refusal and no media for the denied viewer. A targeted `QA_BACKEND_ERRORS_ONLY=1` run verified the missing social DNA and backend disconnection states after that interruption.

- [UI matrix and accessibility results](ui-matrix.json)
- [Backend error state results](backend-errors.json)
