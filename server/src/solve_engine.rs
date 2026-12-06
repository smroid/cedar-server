// Copyright (c) 2025 Steven Rosenthal smr@dt3.org
// See LICENSE file in root directory for license terms.

use std::{
    cmp::{max, min},
    ops::DerefMut,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use canonical_error::{
    failed_precondition_error, invalid_argument_error, CanonicalError,
};
use cedar_detect::histogram_funcs::{
    average_top_values, get_level_for_fraction, remove_stars_from_histogram,
};
use cedar_elements::{
    astro_util::{
        alt_az_from_equatorial, angular_separation, bearing_to_celestial,
        celestial_coord_to_j2000, equatorial_from_horizon_camera,
        horizon_from_equatorial_camera, position_angle,
        transform_to_celestial_coords, transform_to_image_coord,
    },
    cedar::{
        FovCatalogEntry, ImageCoord, LatLong,
        PlateSolution as PlateSolutionProto, SlewRequest, ValueStats,
    },
    cedar_common::{CelestialCoord, HorizonCoord},
    cedar_sky::{CatalogEntry, CatalogEntryMatch, Constellation, Ordering},
    cedar_sky_trait::{CedarSkyTrait, LocationInfo},
    hot_pixel_trait::HotPixelTrait,
    image_utils::scale_image_mut,
    imu_trait::{EquatorialCoordinates, ImuTrait},
    solver_trait::{SolveExtension, SolveParams, SolverTrait},
    value_stats::ValueStatsAccumulator,
};
use chrono::{DateTime, Local, Utc};
use image::{GenericImageView, GrayImage};
use imageproc::rect::Rect;
use log::{debug, warn};

use crate::detect_engine::{DetectEngine, DetectResult};

const IMU_INTERPOLATION_INTERVAL: Duration = Duration::from_millis(100);
const MINIMUM_STARS: usize = 4;
// Minimum angular velocity (degrees/sec) below which we suppress IMU
// interpolation when the scope is at rest.
const IMU_MOTION_THRESHOLD_DEG_PER_SEC: f64 = 1.0;

// Width (degrees) of the boresight inset image sent while slewing.
const BORESIGHT_IMAGE_FOV: f64 = 2.0;
// Diameter (degrees) of the circle around the boresight within which the slew
// target is close enough to send the boresight inset image.
const SLEW_TARGET_CLOSE_FOV: f64 = 1.5;

// An active goto target. `coord` is always the J2000 equatorial position that
// drives the plate solve hint and all of the slew geometry; for an alt/az goto
// it is recomputed every frame, since a fixed alt/az point's right ascension
// advances ~15 degrees/hour.
#[derive(Clone, Debug)]
pub struct SlewTargetInfo {
    pub coord: CelestialCoord,

    // Present iff the goto was initiated as a fixed alt/az target.
    pub alt_az: Option<HorizonCoord>,
}

// Pre-solve callback: called before the plate solve to get any active slew
// target and/or sync coordinates. Takes the frame's readout time, which is used
// to convert an alt/az goto target to equatorial coordinates.
// Returns (slew_target, sync_coord).
type PreSolveCallback = Arc<
    dyn Fn(
            SystemTime,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<
                        Output = (
                            Option<SlewTargetInfo>,
                            Option<CelestialCoord>,
                        ),
                    > + Send,
            >,
        > + Send
        + Sync,
>;

// Post-solve callback: called after the plate solve to process the solution
// result and update server/telescope state. Returns an updated observer
// location if one was received (e.g. from a telescope), so that the solve
// engine can update its own state.
type PostSolveCallback = Arc<
    dyn Fn(
            Option<ImageCoord>,
            Option<DetectResult>,
            Option<PlateSolutionProto>,
        ) -> std::pin::Pin<
            Box<dyn std::future::Future<Output = Option<LatLong>> + Send>,
        > + Send
        + Sync,
>;

pub struct SolveEngine {
    // The plate solver we are using.
    solver: Arc<tokio::sync::Mutex<dyn SolverTrait + Send + Sync>>,

    // Our state, shared between SolveEngine methods and the worker thread.
    state: Arc<tokio::sync::Mutex<SolveState>>,

    // Detect engine settings can be adjusted behind our back.
    detect_engine: Arc<tokio::sync::Mutex<DetectEngine>>,

    hot_pixel_map: Option<Arc<tokio::sync::Mutex<dyn HotPixelTrait + Send>>>,

    // Executes worker().
    worker_thread: Option<std::thread::JoinHandle<()>>,

    // Called before the plate solve to get active slew target and sync coords.
    pre_solve_callback: PreSolveCallback,

    // Called after the plate solve to process the solution result.
    post_solve_callback: PostSolveCallback,
}

// State shared between worker thread and the SolveEngine methods.
struct SolveState {
    // In align mode, the `catalog_entry_match` is ignored and instead we
    // retrieve bright planets and IAU stars for the solved FOV.
    align_mode: bool,

    cedar_sky: Option<Arc<tokio::sync::Mutex<dyn CedarSkyTrait + Send>>>,
    catalog_entry_match: Option<CatalogEntryMatch>,
    eyepiece_fov: f64, // Degrees; diameter.

    imu_tracker: Option<Arc<tokio::sync::Mutex<dyn ImuTrait + Send>>>,
    use_imu_tracker: bool,
    observer_location: Option<LatLong>,

    frame_id: Option<i32>,

    // Parameters for plate solver. See documentation of Tetra3's
    // solve_from_centroids() function for a description of these items.
    fov_estimate: Option<f64>,
    match_radius: f64,
    match_threshold: f64,
    solve_timeout: Duration,
    // In image coordinates (coordinate space of CapturedImage.image).
    boresight_pixel: Option<ImageCoord>,
    distortion: f64,
    match_max_error: f64,
    return_matches: bool,

    // Set if currently slewing to a target.
    slew_target: Option<CelestialCoord>,

    // Whether the most recent plate solution while slewing produced a
    // boresight inset image. Used for hysteresis on SLEW_TARGET_CLOSE_FOV.
    boresight_image_shown: bool,

    solve_duration_stats: ValueStatsAccumulator,
    solve_other_duration_stats: ValueStatsAccumulator,
    solve_attempt_stats: ValueStatsAccumulator,
    solve_success_stats: ValueStatsAccumulator,
    solve_interval_stats: ValueStatsAccumulator,

    // Time of the last plate solve attempt. Reset to None if a plate solve is
    // not attempted.
    last_solve_attempt_time: Option<Instant>,

    // Estimated time at which `plate_solution` will next be updated.
    eta: Option<Instant>,

    // Monotonically increasing counter assigned to each PlateSolution,
    // including IMU interpolations. Used by consumers to detect new solutions
    // independently of frame_id (which only advances on new camera frames).
    next_solution_id: i32,
    plate_solution: Option<PlateSolution>,
    logged_error: bool,
}

impl SolveEngine {
    pub fn new(
        solver: Arc<tokio::sync::Mutex<dyn SolverTrait + Send + Sync>>,
        cedar_sky: Option<Arc<tokio::sync::Mutex<dyn CedarSkyTrait + Send>>>,
        hot_pixel_map: Option<
            Arc<tokio::sync::Mutex<dyn HotPixelTrait + Send>>,
        >,
        imu_tracker: Option<Arc<tokio::sync::Mutex<dyn ImuTrait + Send>>>,
        detect_engine: Arc<tokio::sync::Mutex<DetectEngine>>,
        stats_capacity: usize,
        pre_solve_callback: PreSolveCallback,
        post_solve_callback: PostSolveCallback,
        observer_location: Option<LatLong>,
    ) -> Result<Self, CanonicalError> {
        Ok(SolveEngine {
            solver,
            state: Arc::new(tokio::sync::Mutex::new(SolveState {
                align_mode: false,
                cedar_sky,
                catalog_entry_match: None,
                eyepiece_fov: 1.0,
                imu_tracker: imu_tracker.clone(),
                use_imu_tracker: imu_tracker.is_some(),
                observer_location,
                frame_id: None,
                fov_estimate: None,
                match_radius: 0.01,
                match_threshold: 1e-5, // TODO: pass in from cmdline arg.
                solve_timeout: Duration::from_secs(1),
                boresight_pixel: None,
                distortion: 0.0,
                match_max_error: 0.005,
                return_matches: true,
                slew_target: None,
                boresight_image_shown: false,
                solve_duration_stats: ValueStatsAccumulator::new(
                    stats_capacity,
                ),
                solve_other_duration_stats: ValueStatsAccumulator::new(
                    stats_capacity,
                ),
                solve_attempt_stats: ValueStatsAccumulator::new(stats_capacity),
                solve_success_stats: ValueStatsAccumulator::new(stats_capacity),
                solve_interval_stats: ValueStatsAccumulator::new(
                    stats_capacity,
                ),
                last_solve_attempt_time: None,
                eta: None,
                next_solution_id: 0,
                plate_solution: None,
                logged_error: false,
            })),
            detect_engine,
            hot_pixel_map,
            worker_thread: None,
            pre_solve_callback,
            post_solve_callback,
        })
    }

    pub async fn set_align_mode(&mut self, align_mode: bool) {
        let mut locked_state = self.state.lock().await;
        locked_state.align_mode = align_mode;
    }

    // Sets the parameters used to retrieve sky catalog entries for the solved
    // FOV.
    pub async fn set_catalog_entry_match(
        &mut self,
        catalog_entry_match: Option<CatalogEntryMatch>,
    ) {
        let mut locked_state = self.state.lock().await;
        locked_state.catalog_entry_match = catalog_entry_match;
    }

    pub async fn set_eyepiece_fov(&mut self, eyepiece_fov: f64) {
        self.state.lock().await.eyepiece_fov = eyepiece_fov;
    }

    pub async fn set_fov_estimate(
        &mut self,
        fov_estimate: Option<f64>,
    ) -> Result<(), CanonicalError> {
        let mut locked_state = self.state.lock().await;
        if fov_estimate.is_some() && fov_estimate.unwrap() <= 0.0 {
            return Err(invalid_argument_error(
                format!(
                    "fov_estimate must be positive; got {}",
                    fov_estimate.unwrap()
                )
                .as_str(),
            ));
        }
        locked_state.fov_estimate = fov_estimate;
        // Don't need to do anything, worker thread will pick up the change when
        // it finishes the current interval.
        Ok(())
    }

    // Sets the boresight pixel. `boresight_pixel` must be in image coordinates
    // (coordinate space of CapturedImage.image).
    pub async fn set_boresight_pixel(
        &mut self,
        boresight_pixel: Option<ImageCoord>,
    ) -> Result<(), CanonicalError> {
        let mut locked_state = self.state.lock().await;
        locked_state.boresight_pixel = boresight_pixel;
        // Don't need to do anything, worker thread will pick up the change when
        // it finishes the current interval.
        Ok(())
    }
    pub async fn boresight_pixel(&self) -> Option<ImageCoord> {
        let locked_state = self.state.lock().await;
        locked_state.boresight_pixel.clone()
    }

    pub async fn set_distortion(
        &mut self,
        distortion: f64,
    ) -> Result<(), CanonicalError> {
        if distortion < -0.2 || distortion > 0.2 {
            return Err(invalid_argument_error(
                format!(
                    "distortion must be in [-0.2, 0.2]; got {}",
                    distortion
                )
                .as_str(),
            ));
        }
        let mut locked_state = self.state.lock().await;
        locked_state.distortion = distortion;
        // Don't need to do anything, worker thread will pick up the change when
        // it finishes the current interval.
        Ok(())
    }

    pub async fn set_match_max_error(
        &mut self,
        match_max_error: f64,
    ) -> Result<(), CanonicalError> {
        if match_max_error < 0.0 {
            return Err(invalid_argument_error(
                format!(
                    "match_max_error must be non-negative; got {}",
                    match_max_error
                )
                .as_str(),
            ));
        }
        let mut locked_state = self.state.lock().await;
        locked_state.match_max_error = match_max_error;
        // Don't need to do anything, worker thread will pick up the change when
        // it finishes the current interval.
        Ok(())
    }

    pub async fn set_solve_timeout(
        &mut self,
        solve_timeout: Duration,
    ) -> Result<(), CanonicalError> {
        let mut locked_state = self.state.lock().await;
        locked_state.solve_timeout = solve_timeout;
        // Don't need to do anything, worker thread will pick up the change when
        // it finishes the current interval.
        Ok(())
    }

    pub async fn set_observer_location(
        &mut self,
        observer_location: Option<LatLong>,
    ) {
        let mut locked_state = self.state.lock().await;
        locked_state.observer_location = observer_location;
        // Don't need to do anything, worker thread will pick up the change when
        // it finishes the current interval.
    }

    // Control whether the IMU is used (if we have one). Is set to false while
    // a test image is being used.
    pub async fn set_use_imu_tracker(&mut self, use_imu_tracker: bool) {
        let imu_tracker = {
            let mut locked_state = self.state.lock().await;
            if locked_state.imu_tracker.is_some() {
                locked_state.use_imu_tracker = use_imu_tracker;
            }
            locked_state.imu_tracker.clone()
        };
        if let Some(imu_tracker) = imu_tracker {
            if !use_imu_tracker {
                imu_tracker.lock().await.clear_session_calibration().await;
            }
        }
    }

    pub async fn clear_plate_solution(&mut self) {
        self.state.lock().await.plate_solution = None;
        self.reset_session_stats().await;
    }

    // Note: we don't currently provide methods to change match_radius,
    // match_threshold, or return_matches. The defaults for these should be
    // fine.

    /// Obtains a result bundle, as configured above. The returned result is
    /// "fresh" in that we either wait to solve a new detect result or return
    /// the result of solving the most recently completed star detection.
    /// This function does not "consume" the information that it returns;
    /// multiple callers will receive the current solve result (or next solve
    /// result, if there is not yet a current result) if `prev_solution_id` is
    /// omitted.
    /// If `prev_solution_id` is supplied, the call blocks while the current
    /// result has the same solution_id.
    /// Returns: the processed result. Returns None if non_blocking and a
    ///     suitable result is not yet available.
    pub async fn get_next_result(
        &mut self,
        prev_solution_id: Option<i32>,
        non_blocking: bool,
    ) -> Option<PlateSolution> {
        // Start worker thread if terminated or not yet started.
        self.start();

        // Get the most recently posted result; wait if there is none yet or the
        // currently posted result is the same as the one the caller has already
        // obtained.
        loop {
            let mut sleep_duration = Duration::from_millis(1);
            {
                let locked_state = self.state.lock().await;
                if locked_state.plate_solution.is_some()
                    && (prev_solution_id.is_none()
                        || prev_solution_id.unwrap()
                            != locked_state
                                .plate_solution
                                .as_ref()
                                .unwrap()
                                .solution_id)
                {
                    // Don't consume it, other clients may want it.
                    return Some(locked_state.plate_solution.clone().unwrap());
                }
                if non_blocking {
                    return None;
                }
                if let Some(eta) = locked_state.eta {
                    let time_to_eta =
                        eta.saturating_duration_since(Instant::now());
                    if time_to_eta > sleep_duration {
                        sleep_duration = time_to_eta;
                    }
                }
            }
            tokio::time::sleep(sleep_duration).await;
        }
    }

    pub async fn reset_session_stats(&mut self) {
        let mut locked_state = self.state.lock().await;
        locked_state.solve_duration_stats.reset_session();
        locked_state.solve_other_duration_stats.reset_session();
        locked_state.solve_attempt_stats.reset_session();
        locked_state.solve_success_stats.reset_session();
        locked_state.solve_interval_stats.reset_session();
    }

    pub async fn estimate_delay(
        &self,
        prev_solution_id: Option<i32>,
    ) -> Option<Duration> {
        let locked_state = self.state.lock().await;
        if locked_state.plate_solution.is_some()
            && (prev_solution_id.is_none()
                || prev_solution_id.unwrap()
                    != locked_state
                        .plate_solution
                        .as_ref()
                        .unwrap()
                        .solution_id)
        {
            Some(Duration::ZERO)
        } else if locked_state.eta.is_some() {
            Some(
                locked_state
                    .eta
                    .unwrap()
                    .saturating_duration_since(Instant::now()),
            )
        } else {
            None
        }
    }

    // TODO: arg specifying directory to save to.
    pub async fn save_image(&self) -> Result<(), CanonicalError> {
        // Grab most recent image.
        let captured_image = &self
            .detect_engine
            .lock()
            .await
            .get_next_result(
                // frame_id=
                None, // non_blocking=
                false,
            )
            .await
            .unwrap()
            .captured_image;
        let image: &GrayImage = &captured_image.image;
        let readout_time: &SystemTime = &captured_image.readout_time;
        let exposure_duration_ms =
            captured_image.capture_params.exposure_duration.as_millis();

        let seconds_since_epoch = readout_time
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let datetime_utc: DateTime<Utc> =
            DateTime::from_timestamp(seconds_since_epoch as i64, 0).unwrap();
        let datetime_local: DateTime<Local> = DateTime::from(datetime_utc);

        // Generate file name.
        let filename = format!(
            "img_{}ms_{}.bmp",
            exposure_duration_ms,
            datetime_local.format("%Y%m%d_%H%M%S")
        );
        // Write to current directory.
        match image.save(filename) {
            Ok(()) => Ok(()),
            Err(x) => Err(failed_precondition_error(
                format!("Error saving file: {:?}", x).as_str(),
            )),
        }
    }

    async fn solve_with_solver(
        solver: Arc<tokio::sync::Mutex<dyn SolverTrait>>,
        star_centroids: &[ImageCoord],
        width: usize,
        height: usize,
        extension: &SolveExtension,
        params: &SolveParams,
        imu_estimate: Option<EquatorialCoordinates>,
    ) -> Result<PlateSolutionProto, CanonicalError> {
        solver
            .lock()
            .await
            .solve_from_centroids(
                star_centroids,
                width,
                height,
                extension,
                params,
                imu_estimate,
            )
            .await
    }

    pub fn start(&mut self) {
        // Has the worker terminated for some reason?
        if self.worker_thread.is_some()
            && self.worker_thread.as_ref().unwrap().is_finished()
        {
            self.worker_thread.take().unwrap();
        }
        if self.worker_thread.is_none() {
            let cloned_solver = self.solver.clone();
            let cloned_state = self.state.clone();
            let cloned_detect_engine = self.detect_engine.clone();
            let hot_pixel_map = self.hot_pixel_map.clone();

            let cloned_pre_solve_callback = self.pre_solve_callback.clone();
            let cloned_post_solve_callback = self.post_solve_callback.clone();
            // Allocate a thread for concurrent execution of solver with
            // other activities.
            // Name the thread we spawn here, not just the runtime's worker
            // pool: block_on() drives the worker future on this thread, so
            // this is where the solve work actually runs.
            self.worker_thread = Some(
                std::thread::Builder::new()
                    .name("solve_engine".to_string())
                    .spawn(move || {
                        let runtime =
                            tokio::runtime::Builder::new_multi_thread()
                                .enable_all()
                                .thread_name("solve_engine_rt")
                                // Single worker suffices: this runtime runs
                                // only the
                                // sequential solve worker loop with no
                                // concurrent tasks.
                                .worker_threads(1)
                                .build()
                                .unwrap();
                        runtime.block_on(async move {
                            SolveEngine::worker(
                                cloned_solver,
                                cloned_state,
                                cloned_detect_engine,
                                hot_pixel_map,
                                cloned_pre_solve_callback,
                                cloned_post_solve_callback,
                            )
                            .await;
                        });
                    })
                    .unwrap(),
            );
        }
    }

    async fn attempt_plate_solve(
        solver: Arc<tokio::sync::Mutex<dyn SolverTrait + Send + Sync>>,
        state: Arc<tokio::sync::Mutex<SolveState>>,
        detect_result: &DetectResult,
        image_time: &SystemTime,
        solve_extension: &SolveExtension,
        solve_params: &SolveParams,
        skip_stars: bool,
    ) -> (Option<PlateSolutionProto>, Option<SystemTime>, Duration) {
        let mut star_centroids = Vec::<ImageCoord>::with_capacity(
            detect_result.star_candidates.len(),
        );
        if !skip_stars {
            for sc in &detect_result.star_candidates {
                star_centroids.push(ImageCoord {
                    x: sc.centroid_x,
                    y: sc.centroid_y,
                });
            }
        }

        // Do we have enough stars to attempt a plate solution?
        let have_stars = star_centroids.len() >= MINIMUM_STARS;

        // image_time is when readout completed (end of exposure), but the
        // gyro/plate-solve pairing and IMU pointing estimate should be
        // anchored to when the sky was actually being observed: the
        // exposure midpoint. The two diverge more as auto-exposure
        // lengthens the exposure duration.
        let exposure_duration = detect_result
            .captured_image
            .capture_params
            .exposure_duration;
        let mid_exposure_time = image_time
            .checked_sub(exposure_duration / 2)
            .unwrap_or(*image_time);

        // Is IMU tracker available and usable?
        let imu_tracker;
        let lat_rad;
        let long_rad;
        {
            let locked_state = state.lock().await;
            imu_tracker = if locked_state.use_imu_tracker
                && locked_state.observer_location.is_some()
            {
                locked_state.imu_tracker.clone()
            } else {
                None
            };
            (lat_rad, long_rad) = if let Some(observer_location) =
                &locked_state.observer_location
            {
                (
                    observer_location.latitude.to_radians(),
                    observer_location.longitude.to_radians(),
                )
            } else {
                (0.0, 0.0)
            };
        }

        let imu_estimate = if let Some(ref tracker) = imu_tracker {
            match tracker
                .lock()
                .await
                .get_estimated_camera_pointing(&mid_exposure_time)
                .await
            {
                Ok(hc) => {
                    // Convert horizon coordinates to equatorial.
                    Some(equatorial_from_horizon_camera(
                        &hc,
                        lat_rad,
                        long_rad,
                        &mid_exposure_time,
                    ))
                }
                Err(e) => {
                    if !have_stars {
                        debug!("No IMU estimate available: {:?}", e);
                    }
                    None
                }
            }
        } else {
            None
        };

        let mut plate_solution_proto: Option<PlateSolutionProto> = None;
        let mut solve_finish_time: Option<SystemTime> = None;
        let mut got_plate_solution_from_stars = false;
        let mut solver_duration = Duration::ZERO;

        if have_stars || imu_estimate.is_some() {
            if !skip_stars {
                let mut locked_state = state.lock().await;
                // Record interval since last solve attempt.
                let now = Instant::now();
                if let Some(last_attempt) = locked_state.last_solve_attempt_time
                {
                    let interval =
                        now.duration_since(last_attempt).as_secs_f64();
                    locked_state.solve_interval_stats.add_value(interval);
                }
                locked_state.last_solve_attempt_time = Some(now);
                locked_state.solve_attempt_stats.add_value(1.0);
                if let Some(recent_stats) =
                    &locked_state.solve_duration_stats.value_stats.recent
                {
                    let solve_duration =
                        Duration::from_secs_f64(recent_stats.mean);
                    locked_state.eta = Some(Instant::now() + solve_duration);
                }
            }
            let t_before_solve = Instant::now();
            let solve_result = Self::solve_with_solver(
                solver.clone(),
                &star_centroids,
                detect_result.captured_image.image.dimensions().0 as usize,
                detect_result.captured_image.image.dimensions().1 as usize,
                &solve_extension,
                &solve_params,
                imu_estimate,
            )
            .await;
            solver_duration = t_before_solve.elapsed();
            // Let's not spam the log with solver non-solutions (whether an
            // outright Err, or an Ok() that had to fall back to the IMU
            // estimate). If the number of detected stars is low, don't
            // bother to log, as this is a trivial source of non-solutions
            // (e.g. due to telescope motion). Empirically, solutions are
            // possible at 12 centroids, and are ~reliable at 20 or more
            // centroids. For logging, we split the difference.
            let loggable_non_solution =
                !skip_stars && star_centroids.len() >= 16;
            let mut non_solution_msg: Option<String> = None;
            match solve_result {
                Err(e) => {
                    if loggable_non_solution {
                        non_solution_msg = Some(format!(
                            "Solver error {:?} with {} centroids",
                            e,
                            star_centroids.len()
                        ));
                    }
                }
                Ok(solution) => {
                    // Did we get a real plate solution (not IMU fallback)?
                    if !solution.solution_from_imu {
                        got_plate_solution_from_stars = true;
                        if let Some(ref tracker) = imu_tracker {
                            // Create HorizonCoordinates from plate solution.
                            let sky_coord =
                                solution.image_sky_coord.as_ref().unwrap();
                            let ec = EquatorialCoordinates {
                                north_roll_angle: solution.roll,
                                ra: sky_coord.ra,
                                dec: sky_coord.dec,
                            };
                            let hc = horizon_from_equatorial_camera(
                                &ec, lat_rad, long_rad, image_time,
                            );
                            tracker
                                .lock()
                                .await
                                .report_true_camera_pointing(
                                    &hc,
                                    &mid_exposure_time,
                                )
                                .await;
                        }
                        // Re-enable logging of the next non-trivial solve
                        // failure.
                        state.lock().await.logged_error = false;
                    } else if loggable_non_solution {
                        // The solver returns Ok() even when it had to fall
                        // back to the IMU estimate, so this case would
                        // otherwise go completely unlogged.
                        non_solution_msg = Some(format!(
                            "Solver fell back to IMU estimate with {} \
                             centroids",
                            star_centroids.len()
                        ));
                    }
                    plate_solution_proto = Some(solution);
                }
            }
            if let Some(msg) = non_solution_msg {
                let mut locked_state = state.lock().await;
                // Don't log if we've just logged a non-solution.
                if !locked_state.logged_error {
                    warn!("{}", msg);
                    locked_state.logged_error = true;
                }
            }
            // Record failure (0.0) for real attempts that didn't yield a
            // star-based solution - covers both the Err arm above and the
            // Ok(imu fallback) arm. Success (1.0) is recorded separately in
            // process_and_post, keyed off the posted solution rather than
            // this intermediate result.
            if !skip_stars && !got_plate_solution_from_stars {
                state.lock().await.solve_success_stats.add_value(0.0);
            }
            solve_finish_time = Some(SystemTime::now());
        } else if !have_stars && !skip_stars {
            // Not enough stars for solve attempt - clear last attempt time
            // so we don't include non-solving periods in interval stats.
            let mut locked_state = state.lock().await;
            locked_state.last_solve_attempt_time = None;
            locked_state.solve_attempt_stats.add_value(0.0);
        }

        // Unlike the solve_success_stats check above, this intentionally
        // also covers the "too few stars to attempt a solve" branch, so the
        // tracker is told pointing is lost whenever we lack a fresh
        // star-based fix - not just when an attempt was made and failed.
        if !got_plate_solution_from_stars && !skip_stars {
            if let Some(ref tracker) = imu_tracker {
                tracker.lock().await.report_camera_pointing_lost().await;
            }
        }

        (plate_solution_proto, solve_finish_time, solver_duration)
    }

    async fn process_and_post(
        state: Arc<tokio::sync::Mutex<SolveState>>,
        detect_result: &DetectResult,
        plate_solution_proto: Option<PlateSolutionProto>,
        post_solve_callback: &PostSolveCallback,
        hot_pixel_map: &Option<
            Arc<tokio::sync::Mutex<dyn HotPixelTrait + Send>>,
        >,
        slew_target: Option<SlewTargetInfo>,
        sync_coord: Option<CelestialCoord>,
        solve_finish_time: Option<SystemTime>,
    ) {
        let (width, height) = detect_result.captured_image.image.dimensions();
        let (
            fov_catalog_entries,
            decrowded_fov_catalog_entries,
            boresight_catalog_entry,
            boresight_catalog_entry_distance,
            boresight_constellation,
            slew_request,
            boresight_image,
            boresight_image_region,
        ) = Self::process_plate_solution_result(
            state.clone(),
            detect_result,
            &plate_solution_proto,
            post_solve_callback,
            hot_pixel_map,
            slew_target,
            sync_coord,
            width,
            height,
        )
        .await;
        Self::finalize_and_post_result(
            state,
            detect_result.clone(),
            plate_solution_proto,
            fov_catalog_entries,
            decrowded_fov_catalog_entries,
            boresight_catalog_entry,
            boresight_catalog_entry_distance,
            boresight_constellation,
            slew_request,
            boresight_image,
            boresight_image_region,
            solve_finish_time,
        )
        .await;
    }

    async fn process_plate_solution_result(
        state: Arc<tokio::sync::Mutex<SolveState>>,
        detect_result: &DetectResult,
        plate_solution_proto: &Option<PlateSolutionProto>,
        post_solve_callback: &PostSolveCallback,
        hot_pixel_map: &Option<
            Arc<tokio::sync::Mutex<dyn HotPixelTrait + Send>>,
        >,
        slew_target: Option<SlewTargetInfo>,
        sync_coord: Option<CelestialCoord>,
        width: u32,
        height: u32,
    ) -> (
        Option<Vec<FovCatalogEntry>>,
        Option<Vec<FovCatalogEntry>>,
        Option<FovCatalogEntry>,
        Option<f32>,
        Option<Constellation>,
        Option<SlewRequest>,
        Option<GrayImage>,
        Option<Rect>,
    ) {
        let mut fov_catalog_entries: Option<Vec<FovCatalogEntry>> = None;
        let mut decrowded_fov_catalog_entries: Option<Vec<FovCatalogEntry>> =
            None;
        let mut boresight_catalog_entry: Option<FovCatalogEntry> = None;
        let mut boresight_catalog_entry_distance: Option<f32> = None;
        let mut boresight_constellation: Option<Constellation> = None;
        let mut slew_request = None;
        let mut boresight_image: Option<GrayImage> = None;
        let mut boresight_image_region: Option<Rect> = None;

        let (align_mode, boresight_pixel, cedar_sky, eyepiece_fov) = {
            let locked_state = state.lock().await;
            (
                locked_state.align_mode,
                locked_state.boresight_pixel.clone(),
                locked_state.cedar_sky.clone(),
                locked_state.eyepiece_fov,
            )
        };

        let image = &detect_result.captured_image.image;

        if plate_solution_proto.is_none() {
            if !align_mode {
                if let Some(observer_location) = post_solve_callback(
                    boresight_pixel,
                    Some(detect_result.clone()),
                    None,
                )
                .await
                {
                    state.lock().await.observer_location =
                        Some(observer_location);
                }
            }
        } else {
            let psp = plate_solution_proto.as_ref().unwrap();
            let boresight_coords = if psp.target_sky_coord.is_empty() {
                psp.image_sky_coord.as_ref().unwrap().clone()
            } else {
                psp.target_sky_coord[0].clone()
            };
            let mut rotation_matrix: [f64; 9] = [0.0; 9];
            for (idx, &c) in psp.rotation_matrix.iter().enumerate() {
                rotation_matrix[idx] = c;
            }
            if !psp.solution_from_imu {
                state.lock().await.solve_success_stats.add_value(1.0);
            }

            // Update hot pixel map with the full (unfiltered) star candidates
            // and the solved sky position. Skip IMU estimate, which occurs when
            // the image does not have good stars.
            if let Some(ref hpm) = hot_pixel_map {
                if !psp.solution_from_imu {
                    hpm.lock().await.update_hot_pixel_map(
                        &detect_result.star_candidates,
                        Some(boresight_coords.clone()),
                    );
                }
            }

            if !align_mode {
                // Process the plate solution result (update motion estimator,
                // etc).
                if let Some(observer_location) = post_solve_callback(
                    boresight_pixel.clone(),
                    Some(detect_result.clone()),
                    Some(psp.clone()),
                )
                .await
                {
                    state.lock().await.observer_location =
                        Some(observer_location);
                }

                // If we're slewing, see if the boresight is close enough to
                // the slew target that Cedar Aim should display an inset image
                // of the region around the boresight.
                if let Some(slew_target) = &slew_target {
                    let target_coords_j2000 =
                        celestial_coord_to_j2000(&slew_target.coord);
                    let boresight_image_shown =
                        state.lock().await.boresight_image_shown;
                    (slew_request, boresight_image_region, boresight_image) =
                        Self::handle_slew(
                            &cedar_sky,
                            &target_coords_j2000,
                            &slew_target.alt_az,
                            image,
                            &boresight_coords,
                            &boresight_pixel,
                            psp,
                            boresight_image_shown,
                            width,
                            height,
                        )
                        .await;
                    state.lock().await.boresight_image_shown =
                        boresight_image.is_some();
                } else {
                    state.lock().await.boresight_image_shown = false;
                }
                if let Some(sync_coord) = sync_coord {
                    // SkySafari user has invoked "Sync" operation on some
                    // sky object, indicating that this object is centered at
                    // the telescope boresight. We update the boresight pixel
                    // accordingly.
                    // First, translate `sync_coord` to image coordinates.
                    let sync_coord = celestial_coord_to_j2000(&sync_coord);
                    let xy = transform_to_image_coord(
                        &[sync_coord.ra, sync_coord.dec],
                        width as usize,
                        height as usize,
                        psp.fov,
                        &rotation_matrix,
                        psp.distortion.unwrap(),
                    );
                    let img_coord = ImageCoord { x: xy[0], y: xy[1] };
                    state.lock().await.boresight_pixel = Some(img_coord);
                    // Note: we should update the boresight in the saved
                    // preferences, but we don't have access to the
                    // cedar_server logic here. Instead, we leave it to
                    // the cedar_server logic to notice the boresight
                    // change and update the saved prefs.
                }
            } // !align_mode

            if let Some(sky) = &cedar_sky {
                let (mut catalog_entry_match, observer_location) = {
                    let locked_state = state.lock().await;
                    (
                        locked_state.catalog_entry_match.clone().unwrap(),
                        locked_state.observer_location.clone(),
                    )
                };
                if align_mode {
                    // Replace catalog_entry_match.
                    catalog_entry_match = CatalogEntryMatch {
                        faintest_magnitude: Some(4),
                        match_catalog_label: false,
                        catalog_label: vec![],
                        match_object_type_label: true,
                        object_type_label: vec![
                            "star".to_string(),
                            "multiple star".to_string(),
                            "nova star".to_string(),
                            "planet".to_string(),
                        ],
                    };
                }
                let location_info = observer_location.map(|loc| LocationInfo {
                    observer_location: loc,
                    observing_time: detect_result.captured_image.readout_time,
                });
                let result = Self::query_fov_catalog_entries(
                    sky,
                    &catalog_entry_match,
                    width,
                    height,
                    psp.fov,
                    psp.distortion.unwrap(),
                    &rotation_matrix,
                    location_info,
                )
                .await;
                (fov_catalog_entries, decrowded_fov_catalog_entries) =
                    (Some(result.0), Some(result.1));

                // Find the displayed catalog entry closest to the boresight.
                // Coordinates are in image coordinates, matching
                // boresight_pixel.
                let center = ImageCoord {
                    x: width as f64 / 2.0,
                    y: height as f64 / 2.0,
                };
                let bp = boresight_pixel.as_ref().unwrap_or(&center);
                let eyepiece_fov_radius_px =
                    (eyepiece_fov / 2.0) / (psp.fov / width as f64);
                let mut best_dist_sq = f64::MAX;
                let all_displayed_entries = fov_catalog_entries
                    .iter()
                    .flatten()
                    .chain(decrowded_fov_catalog_entries.iter().flatten());
                for fce in all_displayed_entries {
                    if let Some(pos) = &fce.image_pos {
                        let dx = pos.x - bp.x;
                        let dy = pos.y - bp.y;
                        let dist_sq = dx * dx + dy * dy;
                        if dist_sq < best_dist_sq {
                            best_dist_sq = dist_sq;
                            boresight_catalog_entry = Some(fce.clone());
                        }
                    }
                }
                if boresight_catalog_entry.is_some() {
                    boresight_catalog_entry_distance = Some(
                        (best_dist_sq.sqrt() / eyepiece_fov_radius_px) as f32,
                    );
                }

                // Use boresight_catalog_entry's constellation if we have such
                // an entry. We might not: the catalog query that produced the
                // candidates applies the user's filters, so the boresight can
                // have no entry near it. In that case we determine the
                // constellation from the boresight coordinates.
                boresight_constellation = match &boresight_catalog_entry {
                    Some(bce) => {
                        bce.entry.as_ref().unwrap().constellation.clone()
                    }
                    None => {
                        sky.lock()
                            .await
                            .constellation_at(&boresight_coords)
                            .await
                    }
                };
            }
        }

        (
            fov_catalog_entries,
            decrowded_fov_catalog_entries,
            boresight_catalog_entry,
            boresight_catalog_entry_distance,
            boresight_constellation,
            slew_request,
            boresight_image,
            boresight_image_region,
        )
    }

    async fn finalize_and_post_result(
        state: Arc<tokio::sync::Mutex<SolveState>>,
        detect_result: DetectResult,
        plate_solution_proto: Option<PlateSolutionProto>,
        fov_catalog_entries: Option<Vec<FovCatalogEntry>>,
        decrowded_fov_catalog_entries: Option<Vec<FovCatalogEntry>>,
        boresight_catalog_entry: Option<FovCatalogEntry>,
        boresight_catalog_entry_distance: Option<f32>,
        boresight_constellation: Option<Constellation>,
        slew_request: Option<SlewRequest>,
        boresight_image: Option<GrayImage>,
        boresight_image_region: Option<Rect>,
        solve_finish_time: Option<SystemTime>,
    ) {
        let (
            solve_duration_stats,
            solve_other_duration_stats,
            solve_attempt_stats,
            solve_success_stats,
            solve_interval_stats,
        ) = {
            let locked_state = state.lock().await;
            (
                locked_state.solve_duration_stats.value_stats.clone(),
                locked_state.solve_other_duration_stats.value_stats.clone(),
                locked_state.solve_attempt_stats.value_stats.clone(),
                locked_state.solve_success_stats.value_stats.clone(),
                locked_state.solve_interval_stats.value_stats.clone(),
            )
        };

        let mut locked_state = state.lock().await;
        let solution_id = locked_state.next_solution_id;
        locked_state.next_solution_id = solution_id.wrapping_add(1);
        locked_state.plate_solution = Some(PlateSolution {
            solution_id,
            detect_result,
            plate_solution: plate_solution_proto,
            fov_catalog_entries,
            decrowded_fov_catalog_entries,
            boresight_catalog_entry,
            boresight_catalog_entry_distance,
            boresight_constellation,
            slew_request,
            boresight_image,
            boresight_image_region,
            solve_finish_time,
            solve_duration_stats,
            solve_other_duration_stats,
            solve_attempt_stats,
            solve_success_stats,
            solve_interval_stats,
        });
    }

    async fn worker(
        solver: Arc<tokio::sync::Mutex<dyn SolverTrait + Send + Sync>>,
        state: Arc<tokio::sync::Mutex<SolveState>>,
        detect_engine: Arc<tokio::sync::Mutex<DetectEngine>>,
        hot_pixel_map: Option<
            Arc<tokio::sync::Mutex<dyn HotPixelTrait + Send>>,
        >,
        pre_solve_callback: PreSolveCallback,
        post_solve_callback: PostSolveCallback,
    ) {
        debug!("Starting solve engine");
        let mut last_detect_result: Option<DetectResult> = None;

        let mut slew_target: Option<SlewTargetInfo> = None;
        let mut sync_coord: Option<CelestialCoord> = None;
        let mut solve_extension = SolveExtension::default();
        let mut solve_params = SolveParams::default();
        let effective_hpm = &hot_pixel_map;
        loop {
            // Check for a new detect result without blocking.
            let frame_id = state.lock().await.frame_id;
            let new_detect_result = detect_engine
                .lock()
                .await
                .get_next_result(frame_id, /* non_blocking= */ true)
                .await;

            if let Some(detect_result) = new_detect_result {
                // New camera frame: full star-based solve.
                state.lock().await.deref_mut().frame_id =
                    Some(detect_result.frame_id);

                // Call pre-solve callback to get current slew target and sync
                // coords.
                (slew_target, sync_coord) = pre_solve_callback(
                    detect_result.captured_image.readout_time,
                )
                .await;

                {
                    let mut locked_state = state.lock().await;
                    locked_state.eta = None;
                    locked_state.slew_target =
                        slew_target.as_ref().map(|st| st.coord.clone());

                    // Set up solve arguments.
                    solve_extension = SolveExtension::default();
                    solve_params = SolveParams::default();
                    if let Some(fov) = locked_state.fov_estimate {
                        solve_params.fov_estimate = Some((fov, fov / 10.0));
                    }
                    solve_params.match_radius = Some(locked_state.match_radius);
                    solve_params.match_threshold =
                        Some(locked_state.match_threshold);
                    solve_params.solve_timeout =
                        Some(locked_state.solve_timeout);
                    if let Some(boresight_pixel) = &locked_state.boresight_pixel
                    {
                        solve_extension.target_pixel =
                            Some(vec![boresight_pixel.clone()]);
                    }
                    if let Some(st) = &slew_target {
                        solve_extension.target_sky_coord =
                            Some(vec![st.coord.clone()]);
                    }
                    solve_params.distortion = Some(locked_state.distortion);
                    solve_params.match_max_error =
                        Some(locked_state.match_max_error);
                    solve_extension.return_matches =
                        locked_state.return_matches;
                    solve_extension.return_catalog = true;
                    solve_extension.return_rotation_matrix = true;
                }

                let frame_start_time = Instant::now();
                let (plate_solution_proto, solve_finish_time, solver_duration) =
                    Self::attempt_plate_solve(
                        solver.clone(),
                        state.clone(),
                        &detect_result,
                        &detect_result.captured_image.readout_time,
                        &solve_extension,
                        &solve_params,
                        // skip_stars=
                        false,
                    )
                    .await;

                let did_attempt_solve =
                    state.lock().await.last_solve_attempt_time.is_some();

                // process_and_post() includes the Cedar Sky catalog query
                // (in process_plate_solution_result()), so its time belongs
                // in solve_other_duration_stats ("misc" in the UI) alongside
                // the rest of attempt_plate_solve()'s non-solver work -
                // otherwise catalog query time has nowhere to be seen and
                // just shows up as a bigger solve_interval on the next frame.
                Self::process_and_post(
                    state.clone(),
                    &detect_result,
                    plate_solution_proto,
                    &post_solve_callback,
                    effective_hpm,
                    slew_target.clone(),
                    sync_coord.clone(),
                    solve_finish_time,
                )
                .await;

                let elapsed = frame_start_time.elapsed();
                if did_attempt_solve {
                    let mut locked_state = state.lock().await;
                    locked_state
                        .solve_duration_stats
                        .add_value(solver_duration.as_secs_f64());
                    locked_state.solve_other_duration_stats.add_value(
                        elapsed.saturating_sub(solver_duration).as_secs_f64(),
                    );
                }

                last_detect_result = Some(detect_result);
            } else if let Some(ref detect_result) = last_detect_result {
                // No new camera frame; post an IMU-only update if IMU is usable
                // and the scope is moving (to avoid sawtooth drift at rest).
                let imu_tracker = {
                    let locked_state = state.lock().await;
                    if locked_state.use_imu_tracker
                        && locked_state.imu_tracker.is_some()
                        && locked_state.observer_location.is_some()
                    {
                        locked_state.imu_tracker.clone()
                    } else {
                        None
                    }
                };
                let do_imu_interpolation =
                    if let Some(ref tracker) = imu_tracker {
                        match tracker
                            .lock()
                            .await
                            .get_angular_velocity_magnitude()
                            .await
                        {
                            Ok((v, _)) => v >= IMU_MOTION_THRESHOLD_DEG_PER_SEC,
                            Err(_e) => false,
                        }
                    } else {
                        false
                    };
                if do_imu_interpolation {
                    let (imu_plate_solution_proto, imu_solve_finish_time, _) =
                        Self::attempt_plate_solve(
                            solver.clone(),
                            state.clone(),
                            detect_result,
                            &SystemTime::now(),
                            &solve_extension,
                            &solve_params,
                            // skip_stars=
                            true,
                        )
                        .await;
                    Self::process_and_post(
                        state.clone(),
                        detect_result,
                        imu_plate_solution_proto,
                        &post_solve_callback,
                        effective_hpm,
                        slew_target.clone(),
                        sync_coord.clone(),
                        imu_solve_finish_time,
                    )
                    .await;
                }
            }

            // Sleep until the next camera frame is expected or the IMU
            // interpolation interval elapses, whichever comes first.
            let current_frame_id = state.lock().await.frame_id;
            let sleep_duration = if let Some(eta) = detect_engine
                .lock()
                .await
                .estimate_delay(current_frame_id)
                .await
            {
                eta.min(IMU_INTERPOLATION_INTERVAL)
            } else {
                IMU_INTERPOLATION_INTERVAL
            };
            tokio::time::sleep(sleep_duration.max(Duration::from_millis(1)))
                .await;
        } // loop.
    } // worker

    // Given a target, finds the closest catalog entry within 1 arcmin.
    async fn get_catalog_entry_for_target(
        cedar_sky: &Arc<tokio::sync::Mutex<dyn CedarSkyTrait + Send>>,
        target_coords: &CelestialCoord,
    ) -> Option<CatalogEntry> {
        let query_result = cedar_sky
            .lock()
            .await
            .query_catalog_entries(
                // max_distance=
                Some(1.0 / 60.0), // 1 arcmin.
                // min_elevation=
                None,
                // faintest_magnitude=
                None,
                // match_catalog_label=
                false,
                // catalog_label=
                &[],
                // match_object_type_label=
                false,
                // object_type_label=
                &[],
                // text_search
                None,
                // ordering=
                Some(Ordering::SkyLocation),
                // decrowd_distance=
                None,
                // limit_result
                None,
                // sky_location
                Some(target_coords.clone()),
                // location_info=
                None,
            )
            .await;
        if let Err(e) = query_result {
            warn!("Error querying sky catalog: {:?}", e);
            return None;
        }
        let (selected_catalog_entries, _overflow) = query_result.unwrap();
        selected_catalog_entries
            .into_iter()
            .next()
            .map(|sce| sce.entry.unwrap())
    }

    // `target_coords` is the J2000 position of the goto target. `target_alt_az`
    // is present iff the goto was initiated as a fixed alt/az target, in which
    // case it is reported in place of the equatorial target.
    async fn handle_slew(
        cedar_sky: &Option<Arc<tokio::sync::Mutex<dyn CedarSkyTrait + Send>>>,
        target_coords: &CelestialCoord,
        target_alt_az: &Option<HorizonCoord>,
        image: &GrayImage,
        boresight_coords: &CelestialCoord,
        boresight_pixel: &Option<ImageCoord>,
        plate_solution: &PlateSolutionProto,
        boresight_image_shown: bool,
        width: u32,
        height: u32,
    ) -> (Option<SlewRequest>, Option<Rect>, Option<GrayImage>) {
        // Exactly one of `target` and `target_alt_az` is populated.
        let mut slew_request = SlewRequest {
            target: match target_alt_az {
                Some(_) => None,
                None => Some(target_coords.clone()),
            },
            target_alt_az: target_alt_az.clone(),
            ..Default::default()
        };
        let bs_ra = boresight_coords.ra.to_radians();
        let bs_dec = boresight_coords.dec.to_radians();
        let st_ra = target_coords.ra.to_radians();
        let st_dec = target_coords.dec.to_radians();
        slew_request.target_distance =
            Some(angular_separation(bs_ra, bs_dec, st_ra, st_dec).to_degrees());

        // Bearing to the target, taken directly from the rotation matrix.
        // See bearing_to_celestial(): the equivalent position_angle() + roll
        // is unstable when the boresight is near a celestial pole, which
        // would make the slew arrow swing wildly near the NCP.
        let mut angle = if plate_solution.rotation_matrix.len() == 9 {
            let mut rot = [0.0_f64; 9];
            rot.copy_from_slice(&plate_solution.rotation_matrix);
            bearing_to_celestial(st_ra, st_dec, &rot).to_degrees() % 360.0
        } else {
            (position_angle(bs_ra, bs_dec, st_ra, st_dec).to_degrees()
                + plate_solution.roll)
                % 360.0
        };
        // Arrange for angle to be 0..360.
        if angle < 0.0 {
            angle += 360.0;
        }
        slew_request.target_angle = Some(angle);

        // An alt/az goto has no catalog identity: the target is a direction in
        // the sky, not an object.
        if target_alt_az.is_none() {
            if let Some(cedar_sky) = cedar_sky {
                // See if Cedar-sky has a catalog object corresponding to the
                // slew target's RA/Dec.
                slew_request.target_catalog_entry =
                    Self::get_catalog_entry_for_target(
                        cedar_sky,
                        target_coords,
                    )
                    .await;
            }
        }

        if plate_solution.target_pixel.is_empty() {
            return (Some(slew_request), None, None);
        }
        let img_coord = &plate_solution.target_pixel[0];
        if img_coord.x < 0.0 {
            return (Some(slew_request), None, None);
        }

        let target_image_coord = ImageCoord {
            x: img_coord.x,
            y: img_coord.y,
        };
        slew_request.image_pos = Some(target_image_coord.clone());
        // Is the target's image_pos close to the boresight's image position?
        let boresight_pos;
        if let Some(bp) = boresight_pixel {
            boresight_pos = bp.clone();
        } else {
            boresight_pos = ImageCoord {
                x: width as f64 / 2.0,
                y: height as f64 / 2.0,
            };
        }
        let deg_per_px = plate_solution.fov / width as f64;
        // Hysteresis: once the inset image is being sent, keep sending it until
        // the target moves a bit further out, so the inset doesn't flicker
        // when the target hovers near the threshold.
        let close_fov = if boresight_image_shown {
            SLEW_TARGET_CLOSE_FOV + 0.1
        } else {
            SLEW_TARGET_CLOSE_FOV
        };
        let target_close_threshold = (close_fov / 2.0) / deg_per_px;
        let target_boresight_distance = ((target_image_coord.x
            - boresight_pos.x)
            * (target_image_coord.x - boresight_pos.x)
            + (target_image_coord.y - boresight_pos.y)
                * (target_image_coord.y - boresight_pos.y))
            .sqrt();
        if target_boresight_distance >= target_close_threshold {
            return (Some(slew_request), None, None);
        }

        let image_rect = Rect::at(0, 0).of_size(width, height);
        // Get a sub-image centered on the boresight.
        let bs_image_size = ((BORESIGHT_IMAGE_FOV / deg_per_px).round() as u32)
            .clamp(1, min(width, height));
        let mut boresight_image_region = Some(
            Rect::at(
                boresight_pos.x as i32 - bs_image_size as i32 / 2,
                boresight_pos.y as i32 - bs_image_size as i32 / 2,
            )
            .of_size(bs_image_size, bs_image_size),
        );
        boresight_image_region = Some(
            boresight_image_region
                .unwrap()
                .intersect(image_rect)
                .unwrap(),
        );
        // We scale up the pixel values in the sub_image for good display
        // visibility.
        let mut boresight_image = Some(
            image
                .view(
                    boresight_image_region.unwrap().left() as u32,
                    boresight_image_region.unwrap().top() as u32,
                    boresight_image_region.unwrap().width(),
                    boresight_image_region.unwrap().height(),
                )
                .to_image(),
        );
        let mut histogram: [u32; 256] = [0_u32; 256];
        for pixel_value in boresight_image.as_ref().unwrap().pixels() {
            histogram[pixel_value.0[0] as usize] += 1;
        }
        // Compute peak_value as the average of the 5 brightest pixels.
        let peak_pixel_value = max(average_top_values(&histogram, 5), 64);
        remove_stars_from_histogram(&mut histogram, /* sigma= */ 8.0);
        let min_pixel_value = get_level_for_fraction(&histogram, 0.9);
        scale_image_mut(
            boresight_image.as_mut().unwrap(),
            min_pixel_value as u8,
            peak_pixel_value,
            // gamma=
            0.7,
        );

        (Some(slew_request), boresight_image_region, boresight_image)
    } // handle_slew

    fn make_fov_catalog_entry(
        entry: &CatalogEntry,
        width: usize,
        height: usize,
        fov: f64,
        distortion: f64,
        rotation_matrix: &[f64; 9],
    ) -> FovCatalogEntry {
        let coord = entry.coord.clone().unwrap();
        let img_coord = transform_to_image_coord(
            &[coord.ra, coord.dec],
            width,
            height,
            fov,
            rotation_matrix,
            distortion,
        );
        FovCatalogEntry {
            entry: Some(entry.clone()),
            image_pos: Some(ImageCoord {
                x: img_coord[0],
                y: img_coord[1],
            }),
            deduped_entries: Vec::new(), // Filled in by the caller.
            altitude: None,
            azimuth: None,
        }
    }

    // Returns two lists of FovCatalogEntry. The first one is the entries that
    // survived decrowding (they are brighter than very nearby entries); the
    // second one is the decrowded entries (close to an entry in the first
    // collection but fainter).
    async fn query_fov_catalog_entries(
        cedar_sky: &Arc<tokio::sync::Mutex<dyn CedarSkyTrait + Send>>,
        catalog_entry_match: &CatalogEntryMatch,
        width: u32,
        height: u32,
        fov: f64,
        distortion: f64,
        rotation_matrix: &[f64; 9],
        location_info: Option<LocationInfo>,
    ) -> (Vec<FovCatalogEntry>, Vec<FovCatalogEntry>) {
        let mut answer = Vec::<FovCatalogEntry>::new(); // Decrowd survivors.
        let mut culled = Vec::<FovCatalogEntry>::new(); // Decrowd victims.

        // Extract lat/long/time for alt/az computation on decrowded entries,
        // before location_info is consumed by query_catalog_entries.
        let observer_alt_az_params = location_info.as_ref().map(|loc| {
            (
                loc.observer_location.latitude.to_radians(),
                loc.observer_location.longitude.to_radians(),
                loc.observing_time,
            )
        });

        // What gets displayed is serve_engine's central square crop (side
        // `height`), rotated by an angle not settled until it runs. Query
        // the crop's circumscribing circle, which that rotation doesn't
        // change. Centered on the crop, not the boresight: the crop is
        // always centered on the sensor, but the boresight can be anywhere,
        // and that offset would leave the far corners short.
        // See ImageRotator::get_cropped_region.
        let center_coords = transform_to_celestial_coords(
            &[width as f64 / 2.0, height as f64 / 2.0],
            width as usize,
            height as usize,
            fov,
            rotation_matrix,
            distortion,
        );
        let center_coords = CelestialCoord {
            ra: center_coords[0],
            dec: center_coords[1],
            // J2000, as `rotation_matrix` (from the plate solution) is.
            epoch: None,
        };
        let deg_per_pixel = fov / width as f64;
        let half_diagonal_px = height as f64 * std::f64::consts::SQRT_2 / 2.0;
        let radius_deg = half_diagonal_px * deg_per_pixel;

        let query_result = cedar_sky
            .lock()
            .await
            .query_catalog_entries(
                // max_distance=
                Some(radius_deg),
                // min_elevation=
                None,
                catalog_entry_match.faintest_magnitude,
                catalog_entry_match.match_catalog_label,
                &catalog_entry_match.catalog_label,
                catalog_entry_match.match_object_type_label,
                &catalog_entry_match.object_type_label,
                // text_search
                None,
                // ordering=
                None,
                // TODO: parameter for decrowd factor.
                // decrowd_distance=
                Some(3600.0 * fov / 15.0), // Arcsec.
                // limit_result
                None,
                // sky_location
                Some(center_coords),
                // location_info=
                location_info,
            )
            .await;
        if let Err(e) = query_result {
            warn!("Error querying sky catalog: {:?}", e);
            return (answer, culled);
        }

        let selected_catalog_entries = query_result.unwrap().0;
        for sce in selected_catalog_entries {
            let entry = sce.entry.unwrap();
            let altitude = sce.altitude;
            let azimuth = sce.azimuth;
            // Convert each catalog entry's celesital coordinates to image
            // position.
            let mut fce = Self::make_fov_catalog_entry(
                &entry,
                width as usize,
                height as usize,
                fov,
                distortion,
                rotation_matrix,
            );
            fce.altitude = altitude;
            fce.azimuth = azimuth;
            // The object's other designations, so that the client can
            // pick which to label it with; `entry` is not necessarily
            // the most recognizable.
            fce.deduped_entries = sce.deduped_entries;
            answer.push(fce);

            for decrowded in sce.decrowded_entries {
                let mut fce = Self::make_fov_catalog_entry(
                    &decrowded,
                    width as usize,
                    height as usize,
                    fov,
                    distortion,
                    rotation_matrix,
                );
                if let Some((lat, long, time)) = observer_alt_az_params {
                    let coord = decrowded.coord.as_ref().unwrap();
                    let (alt, az, _ha) = alt_az_from_equatorial(
                        coord.ra.to_radians(),
                        coord.dec.to_radians(),
                        lat,
                        long,
                        &time,
                    );
                    fce.altitude = Some(alt.to_degrees());
                    fce.azimuth = Some(az.to_degrees());
                }
                culled.push(fce);
            }
        }
        (answer, culled)
    } // query_fov_catalog_entries
} // impl SolveEngine

#[derive(Clone)]
pub struct PlateSolution {
    // Monotonically increasing ID, incremented on every post including IMU
    // interpolations. Used by consumers to detect any new result regardless
    // of whether the underlying camera frame changed.
    pub solution_id: i32,

    // The detect result used to produce the information in this solve result.
    pub detect_result: DetectResult,

    // The plate solution for `detect_result`. Omitted if a solve was not
    // attempted or it failed.
    pub plate_solution: Option<PlateSolutionProto>,

    // These are the catalog entries, if any, that are in the `detect_result`
    // image's FOV. Order is unspecified.
    // None if there is no Cedar Sky implementation.
    pub fov_catalog_entries: Option<Vec<FovCatalogEntry>>,
    pub decrowded_fov_catalog_entries: Option<Vec<FovCatalogEntry>>,

    // The displayed catalog entry closest to the boresight.
    pub boresight_catalog_entry: Option<FovCatalogEntry>,

    // Distance of boresight_catalog_entry from the boresight, as a multiple
    // of the eyepiece FOV radius.
    pub boresight_catalog_entry_distance: Option<f32>,

    // The constellation of the catalog entry nearest to the boresight,
    // queried with no filters so it is always populated when a plate solution
    // and Cedar Sky are available.
    pub boresight_constellation: Option<Constellation>,

    // If the TelescopePosition has an active slew request, we populate
    // `slew_request` with its information.
    pub slew_request: Option<SlewRequest>,

    // A small crop of `detect_result.captured_image` centered at the
    // boresight. Brightness scaled to full range for visibility. This is
    // present if `slew_request` is present and the slew target is close to
    // the boresight.
    pub boresight_image: Option<GrayImage>,

    // The location of `boresight_image`. Omitted if `boresight_image` is
    // omitted.
    pub boresight_image_region: Option<Rect>,

    // Time at which the plate solve completed. Omitted if a solve was not
    // attempted.
    pub solve_finish_time: Option<SystemTime>,

    // Distribution of attempt_plate_solve() durations.
    pub solve_duration_stats: ValueStats,

    // Distribution of process_plate_solution_result() durations.
    pub solve_other_duration_stats: ValueStats,

    // Fraction of cycles in which a plate solve was attempted.
    pub solve_attempt_stats: ValueStats,

    // Fraction of attempted plate solves succeeded.
    pub solve_success_stats: ValueStats,

    // Time interval between successive plate solve attempts.
    pub solve_interval_stats: ValueStats,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_plate_solution() -> PlateSolutionProto {
        PlateSolutionProto {
            roll: 0.0,
            fov: 10.0,
            // Leaving `target_pixel` empty means the target is not in the
            // image, so handle_slew() returns before doing image geometry.
            ..Default::default()
        }
    }

    // With a rotation matrix present, the slew angle comes from
    // bearing_to_celestial() rather than position_angle()+roll. Away from
    // the pole the two must agree closely; near the pole only the former
    // stays stable.
    #[tokio::test]
    async fn test_handle_slew_angle_uses_rotation_matrix() {
        use cedar_elements::astro_util::to_unit_vector;

        // Build a rotation matrix for a boresight at RA=11, Dec=21 with
        // zero roll, in the solver's convention (row 0 = boresight).
        let build = |ra: f64, dec: f64| -> Vec<f64> {
            let (sr, cr) = ra.to_radians().sin_cos();
            let (sd, cd) = dec.to_radians().sin_cos();
            vec![
                cr * cd,
                sr * cd,
                sd, // boresight
                -sd * cr,
                -sd * sr,
                cd, // camera y
                -sr,
                cr,
                0.0, // camera x
            ]
        };

        let ps = PlateSolutionProto {
            roll: 0.0,
            fov: 10.0,
            rotation_matrix: build(11.0, 21.0),
            ..Default::default()
        };
        let (slew_request, _, _) = SolveEngine::handle_slew(
            // cedar_sky=
            &None,
            &CelestialCoord {
                ra: 10.0,
                dec: 20.0,
                epoch: None,
            },
            // target_alt_az=
            &None,
            &GrayImage::new(100, 100),
            // boresight_coords=
            &CelestialCoord {
                ra: 11.0,
                dec: 21.0,
                epoch: None,
            },
            // boresight_pixel=
            &None,
            &ps,
            // boresight_image_shown=
            false,
            // width=
            100,
            // height=
            100,
        )
        .await;
        let angle = slew_request.unwrap().target_angle.unwrap();

        // Independently: where does the target sit relative to the camera
        // axes? Project it and derive the expected bearing.
        let t = to_unit_vector(10_f64.to_radians(), 20_f64.to_radians());
        let m = build(11.0, 21.0);
        let j = m[3] * t[0] + m[4] * t[1] + m[5] * t[2];
        let k = m[6] * t[0] + m[7] * t[1] + m[8] * t[2];
        let mut expected = j.atan2(k).to_degrees();
        if expected < 0.0 {
            expected += 360.0;
        }
        assert!(
            (angle - expected).abs() < 0.001,
            "angle {} != expected {}",
            angle,
            expected
        );

        // Without a rotation matrix, the legacy position_angle()+roll path
        // is used instead, and gives a different (pole-unstable) answer.
        let mut legacy_ps = ps.clone();
        legacy_ps.rotation_matrix = vec![];
        let (legacy_request, _, _) = SolveEngine::handle_slew(
            // cedar_sky=
            &None,
            &CelestialCoord {
                ra: 10.0,
                dec: 20.0,
                epoch: None,
            },
            // target_alt_az=
            &None,
            &GrayImage::new(100, 100),
            // boresight_coords=
            &CelestialCoord {
                ra: 11.0,
                dec: 21.0,
                epoch: None,
            },
            // boresight_pixel=
            &None,
            &legacy_ps,
            // boresight_image_shown=
            false,
            // width=
            100,
            // height=
            100,
        )
        .await;
        assert!(legacy_request.unwrap().target_angle.is_some());
    }

    #[tokio::test]
    async fn test_handle_slew_ra_dec_target() {
        let (slew_request, _, _) = SolveEngine::handle_slew(
            // cedar_sky=
            &None,
            &CelestialCoord {
                ra: 10.0,
                dec: 20.0,
                epoch: None,
            },
            // target_alt_az=
            &None,
            &GrayImage::new(100, 100),
            // boresight_coords=
            &CelestialCoord {
                ra: 11.0,
                dec: 21.0,
                epoch: None,
            },
            // boresight_pixel=
            &None,
            &test_plate_solution(),
            // boresight_image_shown=
            false,
            // width=
            100,
            // height=
            100,
        )
        .await;

        let slew_request = slew_request.unwrap();
        assert_eq!(slew_request.target.as_ref().unwrap().ra, 10.0);
        assert!(slew_request.target_alt_az.is_none());
        assert!(slew_request.target_distance.is_some());
        assert!(slew_request.target_angle.is_some());
    }

    #[tokio::test]
    async fn test_handle_slew_alt_az_target() {
        let target_alt_az = Some(HorizonCoord {
            altitude: 45.0,
            azimuth: 90.0,
            epoch: None,
        });
        let (slew_request, _, _) = SolveEngine::handle_slew(
            // cedar_sky=
            &None,
            // The equatorial position the alt/az target currently corresponds
            // to; it still drives the distance/angle geometry.
            &CelestialCoord {
                ra: 10.0,
                dec: 20.0,
                epoch: None,
            },
            &target_alt_az,
            &GrayImage::new(100, 100),
            // boresight_coords=
            &CelestialCoord {
                ra: 11.0,
                dec: 21.0,
                epoch: None,
            },
            // boresight_pixel=
            &None,
            &test_plate_solution(),
            // boresight_image_shown=
            false,
            // width=
            100,
            // height=
            100,
        )
        .await;

        let slew_request = slew_request.unwrap();
        // Exactly one of the two target fields is populated.
        assert!(slew_request.target.is_none());
        assert_eq!(slew_request.target_alt_az.as_ref().unwrap().altitude, 45.0);
        assert_eq!(slew_request.target_alt_az.as_ref().unwrap().azimuth, 90.0);
        // An alt/az goto names a direction, not an object.
        assert!(slew_request.target_catalog_entry.is_none());
        // Geometry is still reported.
        assert!(slew_request.target_distance.is_some());
        assert!(slew_request.target_angle.is_some());
    }
}
