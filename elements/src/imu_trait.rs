// Copyright (c) 2025 Steven Rosenthal smr@dt3.org
// See LICENSE file in root directory for license terms.

use std::time::SystemTime;

use async_trait::async_trait;
use canonical_error::CanonicalError;

// Acceleration data from IMU.
#[derive(Debug, Clone, Copy, Default)]
pub struct AccelData {
    // m/s².
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

// Angular velocity data from IMU.
#[derive(Debug, Clone, Copy)]
pub struct GyroData {
    // Degrees/second.
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

// Describes the pointing orientation of a camera in horizon coordinates.
#[derive(Debug, Clone, Copy)]
pub struct HorizonCoordinates {
    // The position angle of the zenith direction in the camera field of view.
    // Angle is measured in degrees, with zero being the image's "up" direction
    // (towards y=0); a positive zenith roll angle means the zenith is
    // counter-clockwise from image "up".
    pub zenith_roll_angle: f64,

    // Altitude (degrees, relative to the local horizon) of the boresight.
    pub altitude: f64,

    // Azimuth (degrees, positive clockwise from north) of the boresight.
    pub azimuth: f64,
}

// Describes the pointing orientation of a camera in equatorial coordinates.
#[derive(Debug, Clone, Copy)]
pub struct EquatorialCoordinates {
    // The position angle of the north direction in the camera field of view.
    // Angle is measured in degrees, with zero being the image's "up" direction
    // (towards y=0); a positive north roll angle means north direction is
    // counter-clockwise from image "up".
    pub north_roll_angle: f64,

    // Right ascension (degrees) of the boresight.
    pub ra: f64,

    // Declination (degrees) of the boresight.
    pub dec: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct ImuState {
    pub timestamp: SystemTime,
    pub accel: AccelData,
    pub gyro: GyroData,
}

// A tap detected on whatever the IMU is rigidly mounted to.
#[derive(Debug, Clone, Copy)]
pub struct TapEvent {
    // When the tap occurred: the timestamp of the IMU sample in which it was
    // detected.
    pub timestamp: SystemTime,

    // Impulse peak (m/s²): how strong the tap was.
    pub peak: f64,
}

// Called for each detected tap. It must return quickly, and must not call
// into the ImuTrait object (it may be invoked during an ImuTrait call).
pub type TapCallback = Box<dyn Fn(TapEvent) + Send + Sync>;

// State for IMU tracker logic.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackerState {
    Motionless,
    Moving,
    Lost,
}

// Gives the current estimate of the gyro zero bias. This is the rotational
// velocity reported for each axis while the gyro is at rest.
#[derive(Debug, Clone, Copy, Default)]
pub struct ZeroBias {
    // Degrees/sec.
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Debug, Clone)]
pub struct TransformCalibration {
    // Gives the fit quality of the current estimate of the camera-to-gyro
    // rotation transform.
    // This is the RMS residual angle distance divided by the angle distance
    // between the points from which the transform estimate was formed. If this
    // value is 0.05 (a decent fit), then during a slew of 100 degrees the
    // expected error in the IMU estimate will be 0.05 * 100 degrees or 5
    // degrees. None if the transform estimate is a fallback that hasn't been
    // fitted to this device's data yet.
    pub transform_error_fraction: Option<f64>,

    // Identifies which gyro axis is parallel to the camera view axis, and the
    // degree of misalignment.
    pub camera_view_gyro_axis: String, // +X, -X, +Y, -Y, +Z, -Z.
    pub camera_view_misalignment: f64, // degrees.

    // Identifies which gyro axis is parallel to the camera up direction, and
    // the degree of misalignment.
    pub camera_up_gyro_axis: String, // +X, -X, +Y, -Y, +Z, -Z.
    pub camera_up_misalignment: f64, // degrees.
}

#[async_trait]
pub trait ImuTrait {
    // Spawns the background worker. Must be called from within a Tokio runtime
    // context, after new().
    fn start(&self);

    // Conveys information obtained from plate solving to the IMU fusion
    // algorithms. The timestamp must be strictly non decreasig for successive
    // calls.
    async fn report_true_camera_pointing(
        &self,
        camera_pointing: &HorizonCoordinates,
        timestamp: &SystemTime,
    );

    // No plate solution is available. This is either due to visual obstruction
    // (clouds, etc) or platform motion preventing star detection.
    async fn report_camera_pointing_lost(&self);

    // Discards the calibration state obtained during this session. Saved
    // calibration state is kept and applies again.
    async fn clear_session_calibration(&self);

    // Discards all calibration state, including saved calibration state, so
    // that calibration starts over from scratch.
    async fn discard_calibration(&self) -> Result<(), CanonicalError>;

    // IMU-derived estimate of camera pointing as of the given time. The
    // timestamp must not precede the timestamp of the most recent
    // report_true_camera_pointing() call.
    async fn get_estimated_camera_pointing(
        &self,
        timestamp: &SystemTime,
    ) -> Result<HorizonCoordinates, CanonicalError>;

    // Returns the current state of the IMU tracker logic.
    async fn get_tracker_state(&self) -> TrackerState;

    // Returns the current calibration state, if any, of the IMU tracker.
    async fn get_calibration(
        &self,
    ) -> (Option<ZeroBias>, Option<TransformCalibration>);

    // Returns the most recent raw IMU reading.
    async fn get_state(&self)
        -> Result<(ImuState, SystemTime), CanonicalError>;

    // Returns the jerk magnitude (m/s³) seen in the most recent samples.
    async fn get_jerk_magnitude(
        &self,
    ) -> Result<(f64, SystemTime), CanonicalError>;

    // Returns the bias-adjusted angular velocity magnitude (degrees/s) seen in
    // the most recent samples. Returns failed_precondition error if there is no
    // IMU calibration.
    async fn get_angular_velocity_magnitude(
        &self,
    ) -> Result<(f64, SystemTime), CanonicalError>;

    // Registers the callback invoked for each detected tap, replacing any
    // previous one; None removes it. See TapCallback for its constraints.
    fn set_tap_callback(&self, callback: Option<TapCallback>);

    // Sets how light a tap is detected, from 0 (least sensitive: firm taps
    // only) to 1 (most sensitive); values outside are clamped. The initial
    // sensitivity is 2/3.
    async fn set_tap_sensitivity(&self, sensitivity: f64);

    // Returns the IMU's model.
    fn get_model(&self) -> String;

    // Saves the IMU's calibrated state. This call blocks on IO.
    fn save_state(&self) -> Result<(), CanonicalError>;
}
