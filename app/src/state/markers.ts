// Which parameters measure a stain, for the analyses that suggest some.

/**
 * What a cytometer records beside its fluorescence: scatter, time, and the
 * bookkeeping of an event, such as the A8's sort position and saturation
 * flags.
 */
const NOT_A_MARKER =
  /^(fsc|ssc|lightloss|time|width|height|event|saturated|sorted$|row$|column$|phaseoffset$|spectraleventwidth$|mergedtriggercount$)/i;

export function isMarker(name: string): boolean {
  return !NOT_A_MARKER.test(name.trim());
}
