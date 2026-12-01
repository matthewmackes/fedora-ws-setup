//! Cameras (new tab): outdoor cameras within 50 miles of Buffalo, with weather and the
//! corresponding police and fire audio, grouped by distance and placed on an offline map.
//!
//! Decisions so far (interview, 2026-11-28): Buffalo centre, 50 mi, US side only; traffic, weather,
//! scenic, harbour and city cameras from official sources, webcam networks and local commercial
//! webcams; bands 0-10 / 10-25 / 25-50 mi nearest first; live video where a stream exists, else a
//! refreshing still; offline minimal map; weather overlay; scanner audio from Broadcastify, OpenMHz
//! and direct streams, linked to each camera's area; one camera and one audio feed at a time.

pub mod aircraft;
pub mod border;
pub mod alert_areas;
pub mod alerts;
pub mod cards;
pub mod camview;
pub mod band;
pub mod chyron;
pub mod console;
pub mod chyron_feed;
pub mod config;
pub mod custom;
pub mod dashboard;
pub mod feeds;
pub mod flow;
pub mod geocode;
pub mod geo;
pub mod hazard_colours;
pub mod highways;
pub mod history;
pub mod infer;
pub mod hud;
pub mod infoband;
pub mod layers;
pub mod keycard;
pub mod labels;
pub mod live;
pub mod logo;
pub mod lucide;
pub mod map_screen;
pub mod mapdata;
pub mod ny511;
pub mod model;
pub mod motion;
pub mod perf;
pub mod peacebridge;
pub mod pins;
pub mod placer;
pub mod precip;
pub mod radar;
pub mod radar_palette;
pub mod refresh;
pub mod scanner;
pub mod scenario;
pub mod scope;
pub mod stages;
pub mod sheet;
pub mod sheet_rows;
pub mod status;
pub mod summary;
pub mod towns;
pub mod terrain;
pub mod text;
pub mod theme;
pub mod tour;
pub mod trails;
pub mod viewer_text;
pub mod zoom;
pub mod still;
pub mod weather;
pub mod web;
