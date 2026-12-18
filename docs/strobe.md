# How cursor trails follow a curve

![Original Kitty, path-based Kitty and timed Strobe marks on the same arc](strobe.svg)

The dotted line shows the path. The white dot marks the current position. The illustration uses simplified line widths and brightness.

## What happens between frames

For constant speed in a straight line, divide speed in pixels per second by the refresh rate. At 2,400 px/s, a cursor travels 40 px per refresh at 60 Hz, 16.7 px at 144 Hz and 10 px at 240 Hz. This assumes a new position at every refresh. Mouse reports, overlay frames and display refreshes can arrive at different rates.

Each recorded frame can show a single arrow while the viewer sees several outlines. With a fixed gaze, successive cursor positions fall on different parts of the retina. When the eye follows the cursor, the eye keeps moving while the display holds each frame. This can produce blur. Contrast and peripheral vision also affect visibility. No single refresh rate removes stepping under all conditions. See [Watson, Ahumada and Farrell (1986)](https://web.stanford.edu/~jefarrel/Publications/1980s/1986_WatsonSampledMotion.pdf) and [Watson (2013)](https://journal.smpte.org/periodicals/SMPTE%20Motion%20Imaging%20Journal/122/2/8/).

The [CIE technical note](https://files.cie.co.at/Pubs/TN/CIE_TN_006-2016.pdf#page=12) distinguishes the stroboscopic effect on a moving object from a phantom array seen during rapid eye movement across a modulated light source. Discrete cursor positions can create a similar pattern. A screen recording alone cannot establish backlight behavior or gaze direction.

## Why Kitty used to cut corners

In `6caa0aa`, the tail and the curve control point moved toward the pointer in straight lines. Each frame moved the tail by a fraction `1 − exp(−4.6 × Δt / T)` of the remaining distance. Both the frame interval Δt and the decay time T use milliseconds. The control point used a coefficient of 11. Averaging two distinct positions on a circle puts the result inside the circle. Straight paths have no such lateral error.

The simulation used a radius of 160 px, a speed of 2,400 px/s and a decay time of 400 ms. These are the inward offsets after two seconds. The midpoint uses a Bézier parameter of 0.5.

| Frames per second | Tail offset (px) | Midpoint offset (px) |
| ---: | ---: | ---: |
| 60 | 62.40 | 30.03 |
| 144 | 62.61 | 31.21 |
| 240 | 62.64 | 31.55 |

Kitty now shortens the ribbon along the measured path. The [circle test](../src/renderer/kitty.rs) samples every millisecond and checks that path vertices stay within 0.01 px of the radius. Real input depends on pixel rounding, mouse speed and report intervals.

## Reading Strobe marks

By default, Strobe places a short dash every 16 ms along the direction of travel. At 600 px/s the marks sit 9.6 px apart. At 2,400 px/s the gap grows to 38.4 px. On a curve, measure this distance along the path. Every fourth mark is larger to make changes in speed easier to see.

The renderer interpolates between reports. Each mark fades in place over ten intervals. Strobe skips long pauses and leaves the display refresh rate unchanged. At 60 Hz, several marks may first appear in the same frame.

Try tracing a circle while looking at its center. Repeat while following the pointer with your eyes. Compare the result with effects disabled, then with Kitty and Strobe.
