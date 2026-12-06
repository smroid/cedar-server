# July 2024

Cedar-server version: 0.1.0

Initial public release.

# August 28 2024

Cedar-server version: 0.2.0

Major updates:

* Expand saved preferences to cover more items, such as observer location.

* Fix "white flash" that occurs when slewing.

* Improve SkySafari integration:
  * Enable "Sync" feature
  * Accept observer geolocation information

# September 7 2024

Cedar-server version: 0.3.0

Major updates:

* New "daylight" alignment mode. During the day, point the telescope at a
  distant landmark, tap Cedar's new "zoom" button, and then tap on the screen
  to tell Cedar what the telescope is aimed at.

* Basic vs. advanced functionality.

* Removed exposure time control. This is now entirely automatic.

* Text size setting.

* Improved night vision theme. Deeper reds, darker panel backgrounds.

* Replaced slider for showing number of detected stars with a circular gauge.
  Tapping the gauge brings up performance stats.

* In setup screen, added enable/disable for focus aids.

# September 21 2024

Cedar-server version: 0.4.0

Major updates:

* 'About' screen giving information about Cedar server and calibration
  results.

* Minor UI improvements such as better tap target sizes.

* UI alert for lack of server connectivity or lack of detected camera.

* Improved menu item styling.

* Listen on port 80 (and also 8080 as before).

* "Demo mode" allowing selectable image files to be used instead of camera.

* Use a "run" directory instead of "src" directory.

* Use Raspberry Pi activity LED to convey Cedar status.
  * blinking: waiting for client to connect
  * off: client is connected

  When Cedar is not running, the activity LED reverts to reflecting
  SD card activity

* Add restart option in addition to shutdown.

# October 12 2024

Cedar-server version: 0.5.0

* Add preference for inverting camera image (rotate 180degrees).

* Fix exposure calibration logic bug.

* Telescope boresight no longer restricted to central third of image.

* Redesign setup mode: focus, then align. Focus and align have
  on-screen prompts; align highlights 3 brightest detections.

* Daylight mode is now applicable to focus as well as align.

* Remove speed/accuracy slider.

* Fix push-to directions layout problems.

# November 15 2024

Cedar-server version: 0.6.0

* Improve server and network reliability.

* Adjust camera gain in daytime focus and align modes.

* Fix bug leading to very long calibration delays.

* Change to rolling logs.

# November 17 2024

Cedar-server version: 0.6.1

* Bug fixes.

# December 15 2024

Cedar-server version: 0.7.0

* Preference for left vs right handed control placement.

* Compact layout for sky location display.
  * Can tap to bring up comprehensive information.
  * Can designate preferred display: ra/dec vs alt/az

* Add preference for screen always on (app only).

* In Setup alignment mode, rotate displayed image to orient zenith up.

* Pinch zoom to change text size.

* Eliminate network-releated hangs (hopefully) trying to fetch fonts.

* Add star count and image noise to performance popup.

* Fix missing alt/az vs. equatorial mount in preferences.

# January 7 2025

Cedar-server version: 0.8.0

* Fix bugs in calibration cancellation logic.

* Remove camera temperature attribute.

* Fix bug in Rpi camera logic regarding discarding images after setting change.

* In align screen, ensure that bright star is highlighted as alignment target
  even if it is so overexposed that it is not detected as a star.

* Fix bug where activity light would blink when Cedar Aim is inactive because
  user is interacting instead with SkySafari.

* Reduce geolocation map resolution.

# January 13 2025

Cedar-server version: 0.8.1

* Fix bug that was hiding geolocation button.

* Update camera logic for Rpi5 compressed raw.

# February 15 2025

Cedar-server version: 0.9.0

* Fixes for high resolution camera modules such as the RPi HQ camera:
  * When downsampling image for display on phone, preserve star brightness.
  * Fix hit testing in alignment screen to make it easier to select
    alignment star.
  * Adjust size of focus assist inset image.

* Improve threading and locking.

* Fix bugs causing 100% CPU usage even when updating at low frequency.

* Fix TelescopePosition implementation to avoid "split updates" in
  SkySafari, eliminating occasional spurious position jumps.

* When calibrating plate solver, use longer exposure to get more stars
  for improved FOV/distortion estimates.

* Goto mode:
  * Show "Re-align" button only when close to target.
  * Adjust slew directions text block placement.
  * Add small icons for up/down and clockwise/counterclockwise.

* Reorganize Rust package structure under cedar-server component.

* Refactor Tetra3 dependency.
  * Move subprocess management into tetra3_server directory.
  * Implement new SolverTrait to use Tetra3 (Cedar-solve).
  * Update protobuf types so that Cedar does not directly depend
    on Tetra3 protobuf types.

# February 20 2025

Cedar-server version: 0.9.1

* Fixes bug where plate solve failures could cause SkySafari to
  stop getting updates until Cedar Aim app is resumed.

* Increases maximum exposure time for color cameras to 2 seconds.

# May 26 2025

Cedar-server version: 0.9.3

* Update plate solver match_threshold to 1e-5, reducing the chance of
  a false solution.

* Fix hanging behavior in solver.

* Improve auto-exposure algorithms.

* Always rotate image to zenith up when not in focus or daytime align mode.

* If calibration fails, stay in current mode (focus or daytime align).

* Other calibration fixes.

* Add interstitial explanation screens for startup, focus, and align.

* Broaden target tap tolerance in align mode.

* Increase text sizes, tweak layouts.

* Improve formatting of push-to directions.

# June 23 2025

Cedar-server version: 0.10.0

* Add more information screens.

* Add "don't show again" checkbox on information screens.

* When changing camera parameters, continue to process images that
  don't yet reflect the parameter change.

* Tweak hot pixel detection logic.

* Auto exposure improvements.

* Update calibration and auto exposure logic to not raise
  exposure too high when trying to increase star count. This
  might fix reported "white out" problems.

* Fix occasional hang on calibration failure.

# July 1 2025

Cedar-server version: 0.11.0

* Display central square crop of camera image instead of full camera image.

* Adjust app layout to take advantage of larger data/control panels around
  square image.

* In about screen camera information, reflect when demo image is being used.

* Don't hold camera lock when waiting for next exposure to be ready; this was
  causing UI responsiveness problems.

* Clean up other locking issues.

* Once LED turns off (when app connects), don't turn LED back on (e.g. when app
  goes to sleep due to screen off etc.).

* Make FOV bullseye more visible in daylight align mode.

* Add haptic feedback in align mode and for re-align.

# August 2 2025

Cedar-server version: 0.12.2

* Update/fix auto-exposure logic.

* Update/fix exposure calibration logic.

* Star count gauge displays moving average rather than instantaneous value.

* Fix daylight mode auto-exposure.

* On exposure calibration failure, UI pops a message identifying reason:
  Too few stars due to lens cap being covered; sky too bright.

* Improved twilight tolerance.

# November 25 2025

Cedar-server version: 0.16.0

* Reorganize "don't show" preference items.

* Allow perf gauge display item to be chosen.

* Daylight focus zoom image.

* Improve server mutex and async logic.

* Improve About screen organization.

* Remove update rate slider (always runs at full speed).

* Draw slew directions in data area instead of overlayed on main image.

* Fix determination of whether slew target is in view.

* Long press on shutdown confirmation clears observer location.

* Fix full screen layout on Pixel phone.

* Layout tweaks for iOS.

# December 15 2025

* Improve focus screen prompts.

* Improve alignment screen prompts.

* Popup feedback when user taps on align target.

* Support LX200 protocol for SkySafari 6 and 7 and Stellarium. Credit to
  https://github.com/oakamil.

* Support Bluetooth for SkySafari to connect to Cedar server. Credit to
  https://github.com/oakamil.

# December 22 2025

* LX200 fixes and improvements.

* Bluetooth fixes and improvements.

# February 20 2026

Cedar-server version: 0.18.0

* Cedar always starts Bluetooth server for SkySafari/Stellarium, don't need to enable.

* Cedar always starts Bluetooth server for Cedar Aim app (Android only; not web app), don't need to enable.

* Make Cedar's Bluetooth device name same as WiFi access point name.

* Provide controls for skipping focus and/or align steps (and restoring them).

* Enable Bluetooth pairing to Cedar at startup; auto-disable after receiving get_frame RPC. Provide control to enable/disable pairing with option to keep pairing on.

* Fix bug in determining whether slew target is on-screen.

* Fix jank when first displaying slew target.

* Fix WiFi access point security configuration; fixes problems with Samsung devices not connecting and iOS warning about insecure connection.

* Picture-in-picture mode for Cedar Aim app (not Web app version). Credit to
  https://github.com/oakamil.

* Reorganized connection loss/recovery dialog.

# April 9 2026

Cedar-server version: 1.0.3

* Fix RPi camera for Raspberry Pi 5.

* Allow imx290 to have shorter exposures.

* Fix alignment confirmation popup "snack bar" to have darker theme.

* Add button to connection dialog to show error.

* Fix iOS layout issues.

* Auto-navigate to map when location information is missing and user tries to select alt/az data.

* Fix bug where restarting Hopper after update would lose the planets.

* Bluetooth device name tracks changes to WiFi access point name.

* Fix problem with SkySafari and Stellarium pairing to Bluetooth.

* Add item under About to list client connections.

* Darken black level in focus zoom window.

* Remove camera exposure time limit preventing shorter exposures.

* Use faster jpeg image encoder.

* Propagate SkySafari and Stellarium observer location into SolveEngine for IMU use.

* Don't enable Bluetooth pairing at Cedar startup. It must be explicitly enabled by user.

* Fix LX200 timezone issues.

* Fix server crash on time regression.

* Favor client set time over telescope set time.

* Guard pipeline processing stages from pegging CPU cores. This might have been causing connection timeouts.

# July 22 2026

Cedar-server version: 1.1.6

* Slightly improve bright sky (twilight) performance.

* Fix bug in "don't show again" logic.

* Add menu item to view Cedar Aim app log.

* Fix bug that could freeze live view.

* Fix WiFi access point compatibility problems that could prevent some
  devices from connecting to Cedar's WiFi network.

* Add control to enable/disable the WiFi access point; when turning WiFi off,
  Bluetooth pairing mode is started automatically so a client can still connect.

* Detect and recover failed Bluetooth connection.

* Reduce image data size over WiFi for smoother, less laggy live view on
  slower connections.

* Fix LX200 (SkySafari/Stellarium) position reporting so objects near 0
  hours right ascension are no longer rejected as invalid.

# August 13 2026

Cedar-server version: 1.2.0

New catalogs (Hopper only):

* Add Washington Double Star (WDS) catalog: double and multiple star
  systems. Off by default (it's large); enable it from catalog selection.

* Add Caldwell catalog.

* Add Bayer designations and HYG-catalog star names.

Rise/set/culmination and alt/az goto:

* Object info now includes rise, set, and culmination (highest point)
  times for the observer's location, along with the azimuth (rise/set) or
  altitude (culmination) at that event. Hopper only.

* Add support for goto by altitude/azimuth, not just RA/Dec.

Performance:

* Improved star detection: better noise estimate, revised centroiding
  algorithm, and better discrimination of hot pixels from real stars.

* Improved gyro (IMU) reliability: detect and recover cleanly from
  dropped-sample gaps and saturated readings that could otherwise corrupt
  Cedar's motion tracking; faster gyro sample rate. Hopper only.

Other fixes and improvements:

* Add a "get image" capability for retrieving a full still image.

* Fix WiFi access point compatibility with additional client devices.

* Fix bug where the reported camera roll angle wasn't returned to the
  client.

* Various logging and reliability improvements.

# August 18 2026

Cedar-server version: 1.3.0

New catalogs (Hopper only):

* Add asteroids and comets to the sky catalog: searchable by name or
  designation, with position and brightness computed live for the current
  time.

Precision improvements:

* Fix planet positions (previously off by up to ~2.6 arcminutes) and Moon
  position (previously off by up to ~16 arcminutes) by switching to a
  higher-precision solution.

# August 30 2026

Cedar-server version: 1.4.0

New catalogs:

* Add the Barnard catalog of dark nebulae (349 objects), including popular
  names for well-known ones such as the Horsehead and Snake nebulae.

* Add Arp's catalog of peculiar galaxies (338 entries), cross-referenced to
  existing NGC, IC, and Messier designations where the same object is
  already in the catalog.

* Fix Caldwell object designations to sort correctly in search results
  (e.g. C9 before C10) by storing them zero-padded internally, matching
  Barnard's convention.

Other improvements:

* Add ordering results by hour angle.

* Add a CPU usage report to server diagnostics.

* Cap the frame rate in focus mode, and other minor performance and
  reliability tweaks.

# September 5 2026

Cedar-server version: 1.5.0

New catalogs:

* Add the Sharpless catalog of HII regions and emission nebulae (313
  entries), cross-referenced to NGC, IC, and Messier designations where the
  same object is already in the catalog.

* Add the Abell catalog of planetary nebulae (73 entries) discovered on the
  Palomar Observatory Sky Survey plates.

* Add the Collinder catalog of open clusters, asterisms, and stellar
  groupings (471 entries), cross-referenced to NGC and IC designations
  where the same object is already in the catalog.

* Add the Herschel 400 observing list (391 entries), the Astronomical
  League's selection from William Herschel's catalog, cross-referenced to
  the corresponding NGC and IC objects.

* Add the AAVSO Binocular Program (154 entries), a selection of bright
  variable stars suited to observing by eye or binoculars, including
  Betelgeuse, Mira, and Chi Cygni.

Other improvements:

* Variable stars now carry both a bright and a dim magnitude, so search
  results and object details can show the full range of brightness rather
  than a single mid-value.

* Fix Messier object designations to sort correctly in search results
  (e.g. M9 before M10) by storing them zero-padded internally, matching
  the convention already used for Caldwell and Barnard.

# September 7 2026

Cedar-server version: 1.5.1

* Search now tolerates a handful of common misspellings, e.g. "cirrus" or
  "serious" for Sirius, "beetlejuice" for Betelgeuse, "pliades" for the
  Pleiades, and "xi" for a Bayer star name mistyped as "zi".

* AAVSO Binocular Program star designations with a space (e.g. "RV Cen")
  are now also searchable as one joined word ("rvcen").

* Fix a bug where an AAVSO variable star's notes (variability type and
  period) did not always reach the merged object when the star's own
  designation resolved through another catalog's alias first.

# September 16 2026

Cedar-server version: 1.5.2

* Initial implementation of Wifi client mode, allowing Cedar to join an
  existing Wifi network instead of only acting as its own access point.
  Untested.

* Add a fast blink option for the activity LED.

* Fix chaotic image rotation near the north celestial pole.

* Reject 0, 0 latitude/longitude from SkySafari, which SkySafari can send
  as a placeholder rather than a real observer location.

* Fix SETUP alignment mode failing to offer a selection target for a very
  bright, overexposed object (e.g. Saturn) when no other catalog object in
  the field of view was available to calibrate against, such as a bright
  planet in an otherwise faint star field.

# September 26 2026

Cedar-server version: 1.6.0

* Wifi client mode: Cedar can now join an existing Wifi network instead of
  only acting as its own access point. Reconnecting to a previously joined
  network no longer requires re-entering its password, and joining can
  specify a timeout. Unsecured networks are also supported.

* Publish the unit's device name via mDNS (previously every unit
  advertised the same hardcoded "cedar.local"), keeping it in sync with
  the Bluetooth adapter name and the AP's SSID.

* Add a device_name field to ServerInformation.

* The activity LED now reflects Wifi mode: it resumes blinking (rather
  than going stale) when Wifi mode changes, uses a fast blink pattern in
  Wifi client mode, and is set correctly at server startup.

# October 4 2026

Cedar-server version: 1.7.0

* Much more reliable IMU calibration. Hopper only.

* Add plumbing so the Connections dialog can show the device model of each
  connected client.

* Cedar Sky search finds more objects. Hopper only.
  * NED notes are searchable, e.g. "Stephan's Quintet" for NGC 7318.
  * Duplicate OpenNGC designations such as IC 11 and NGC 651 are now found
    as aliases of the object they duplicate.

* Fix a SkySafari (LX200) crash when syncing near the zenith, and fix
  coordinate formatting and normalization of precessed coordinates. Credit to
  https://github.com/oakamil.

* Fix a divide-by-zero hazard in plate solving.

* Correct the minimum gain setting for the IMX290 camera family.

* Bluetooth recovery is more robust: the controller hard reset now runs only
  where it applies.

* The get_dependencies function passed to server_main() can now supply the
  camera, which is used instead of the one Cedar would otherwise select.

# October 16 2026

Cedar-server version: 1.7.1

* ASCOM Alpaca: the discovery port is now shared, so other Alpaca servers
  running on the same device can also answer discovery requests. Credit to
  https://github.com/bcolyn.

* The boresight inset shown when nearing a slew target is now a fixed 2
  degrees across, and appears once the target is within 0.75 degrees of the
  boresight. Previously both depended on the eyepiece field of view setting.

* The Connections dialog drops clients that disconnect without closing their
  connection (e.g. an app that was swiped away) within about 40 seconds.

* Displayed images have a slightly darker background, showing less of the
  noise floor.

# October 24 2026

Cedar-server version: 1.7.3

* The boresight inset shown when nearing a slew target no longer flickers on
  and off when the target sits near the 0.75 degree threshold.

* Cedar Sky catalog and search improvements. Hopper only.
  * New VAR catalog of variable star designations (e.g. WZ Cas, R Leo),
    drawn from HYG and AAVSO.
  * Bayer designations now include Latin-letter names (e.g. P Cyg, u Her).
  * Add the Astronomical League carbon star list.
  * Text search ranks exact name matches first, then prefix matches.
  * V-number searches such as "V460 Cyg" now find their objects.

# November 7 2026

Cedar-server version: 1.7.5

* Improved filesystem integrity: settings and other saved files survive the
  power being cut.

# November 20 2026

Cedar-server version: 1.7.6

* More reliable WiFi on Raspberry Pi based Hoppers.

* More filesystem integrity improvements.

# November 21 2026

Cedar-server version: 1.7.7

* More reliable Bluetooth on Raspberry Pi Zero 2 W.

# December 6 2026

Cedar-server version: 1.7.8

* Hopper's gyro tracking no longer needs an initial calibration session.
