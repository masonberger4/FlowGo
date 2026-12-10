"""FlowGo reference implementation of FlowJo 10's polygon-gate rule.

This is the model the Rust engine in crates/flowgo-gate was ported from, kept so that
the test vectors can be regenerated (make_test_vectors.py). It reproduces every event
count and geometric mean FlowJo 10.10.1 stored in the sample workspaces it was checked
on: 1,152 polygon gates and 384 geometric means on 384 samples (two BD FACSDiscover A8
plates and two Bio-Rad ZE5 plates, 2026-12-09). The geometric means agree with the
text in the workspace digit for digit.

The rule:
  1. Each gate axis is turned into an integer bin, 0..N, N = gateResolution (256).
       linear axis: bin = floor((x - minRange) / (maxRange - minRange) * N + 0.5)
       biex axis:   bin = largest k with edge[k] <= x, where edge[k] is FlowJo's
                    4096-channel biexponential table sampled every 16th channel
  2. Gate vertices go through the same two functions, so the polygon has integer
     vertices on that grid.
  3. An event strictly inside the integer polygon (even-odd) is in the gate. An event
     exactly on an edge is in when FlowJo's floating-point on-edge test holds, which
     it does for nearly every lattice point of an edge (see in_flowjo_polygon).
  4. Values of a cytometer with a FlowJo rescale (ZE5: 10000) are scaled in single
     precision before any of this (see flowjo_scaled).
  5. The biex channel used by the geometric mean runs from 0 to 4095.
  6. The geometric mean is a single-precision number: the channels' sum divided by
     the event count in single precision, mapped back through the table in double
     precision, rounded to single precision (see biex_geometric_mean).
  7. A single-precision statistic of 100,000 or more is kept as the decimal digits a
     single-precision loop makes of it, which is not quite the same number
     (see flowjo_stored).
Only the standard library is needed.
"""
import math
import struct
from bisect import bisect_right
from decimal import Decimal, ROUND_HALF_EVEN

GATE_RESOLUTION = 256      # gateResolution attribute of the gate in the .wsp
BIEX_CHANNELS = 4096       # FlowJo's internal biexponential channel range


# ---------------------------------------------------------------- biexponential
def _log_root(b, w):
    """Root d of 2*(ln d - ln b) + w*(d + b) = 0 on (0, b). Newton with bisection
    fallback, run to full convergence. (A port that stops early, as some open
    source readers do, shifts the table by about 8 units at 1e4..1e5 and breaks
    exact agreement.)"""
    if w == 0:
        return b
    x_lo, x_hi = 0.0, b
    d = (x_lo + x_hi) / 2
    dx = abs(x_lo - x_hi)
    dx_last = dx
    fb = -2 * math.log(b) + w * b
    f = 2.0 * math.log(d) + w * b + fb
    df = 2 / d + w
    for _ in range(100):
        if ((d - x_hi) * df - f) * ((d - x_lo) * df - f) >= 0 or abs(2 * f) > abs(dx_last * df):
            dx = (x_hi - x_lo) / 2
            d = x_lo + dx
            if d == x_lo:
                return d
        else:
            dx = f / df
            t = d
            d -= dx
            if d == t:
                return d
        if abs(dx) < 1.0e-12:
            return d
        dx_last = dx
        f = 2 * math.log(d) + w * d + fb
        df = 2 / d + w
        if f < 0:
            x_lo = d
        else:
            x_hi = d
    return d


def biex_table(pos, neg, width_basis, max_value, channels=BIEX_CHANNELS):
    """FlowJo biexponential: data value at each channel 0..channels (channels+1 values,
    strictly increasing). Arguments are the .wsp attributes transforms:pos,
    transforms:neg, transforms:width and transforms:maxRange."""
    ln10 = math.log(10.0)
    decades = pos
    width = math.log10(-width_basis)
    if width < 0.5 or width > 3:
        width = 0.5
    decades -= width / 2
    extra = max(neg, 0.0) + width / 2
    zero = int(extra * channels / (extra + decades))      # truncation is part of the rule
    zero = min(zero, channels // 2)
    if zero > 0:
        decades = extra * channels / zero
    width /= 2 * decades
    positive_range = ln10 * decades
    minimum = max_value / math.exp(positive_range)
    negative_range = _log_root(positive_range, width)
    n = channels + 1                                       # note: divides by channels + 1
    s = math.exp((positive_range + negative_range) * (width + extra / decades))
    pos_t = [math.exp(j / n * positive_range) for j in range(n)]
    neg_t = [s * math.exp(j / n * -negative_range) for j in range(n)]
    s0 = pos_t[zero] - neg_t[zero]
    table = [minimum * (pos_t[j] - neg_t[j] - s0) for j in range(n)]
    for j in range(zero):                                  # odd reflection below the zero channel
        table[j] = -table[2 * zero - j]
    return table


def biex_edges(pos, neg, width_basis, max_value, resolution=GATE_RESOLUTION):
    """Lower data value of each gate bin 0..resolution on a biex axis."""
    step = BIEX_CHANNELS // resolution
    return biex_table(pos, neg, width_basis, max_value)[::step]


# ------------------------------------------------------------------- axis scales
class LinearAxis:
    def __init__(self, min_range, max_range, resolution=GATE_RESOLUTION):
        self.lo, self.hi, self.n = float(min_range), float(max_range), resolution

    def bin(self, x, clamp=True):
        b = math.floor((x - self.lo) / (self.hi - self.lo) * self.n + 0.5)
        return _clamp(b, self.n) if clamp else b


class BiexAxis:
    def __init__(self, pos, neg, width_basis, max_range, resolution=GATE_RESOLUTION):
        self.n = resolution
        self.edges = biex_edges(float(pos), float(neg), float(width_basis), float(max_range), resolution)

    def bin(self, x, clamp=True):
        b = bisect_right(self.edges, x) - 1                # -1 when x is below edge[0]
        return _clamp(b, self.n) if clamp else b


def _clamp(b, n):
    # Events off the axis pile up in the edge bins. NOT settled by the test data
    # (no gate there touches a plot edge): see the spec, "Not yet verified".
    return 0 if b < 0 else (n - 1 if b > n - 1 else b)


def axis_from_wsp(kind, attrs, resolution=GATE_RESOLUTION):
    """kind and attrs as read from the sample's <Transformations> entry."""
    if kind == 'linear':
        return LinearAxis(attrs['minRange'], attrs['maxRange'], resolution)
    if kind == 'biex':
        return BiexAxis(attrs['pos'], attrs['neg'], attrs['width'], attrs['maxRange'], resolution)
    raise NotImplementedError('transform %r has not been checked against FlowJo' % kind)


# ------------------------------------------------------------------ statistics
def biex_channel(table, x):
    """Integer channel 0..4095 FlowJo assigns to a value on a biex-scaled parameter:
    the largest j with table[j] <= x (floor), kept inside 0..4095. Values at or above
    the top of the table, such as a detector's saturated events, get 4095."""
    j = bisect_right(table, x) - 1
    return 0 if j < 0 else min(j, len(table) - 2)


def f32(v):
    """v rounded to single precision. Adding, subtracting, multiplying or dividing two
    single-precision numbers in double precision and rounding the result with this
    gives exactly what the single-precision operation gives."""
    return struct.unpack('f', struct.pack('f', v))[0]


def flowjo_scaled(stored, rescale):
    """A stored value in FlowJo's rescaled units. FlowJo scales in single precision:
    float32(stored) * float32(1 / rescale). Checked for the ZE5 rescale of 10000."""
    if rescale == 1.0:
        return stored
    return f32(f32(stored) * f32(1.0 / rescale))      # the product of two float32 is exact in a double


def biex_geometric_mean(values, table):
    """FlowJo's "Geometric Mean" of a parameter shown on a biex scale. It is NOT
    exp(mean(ln x)). FlowJo adds up the events' integer channels, divides the sum by
    the event count in single precision, maps that mean channel back to a data value
    by linear interpolation in the table in double precision, and rounds the result
    to single precision. What it then keeps is flowjo_stored of that number.

    Checked on 384 stored statistics: all 384 agree with the workspace text digit for
    digit (flowjo_stored_text). Dividing in double precision instead misses 275 of
    them by up to 8 single-precision steps. Not checked for linear or log parameters,
    or for a sum or a count above 2**24 = 16,777,216, where single precision stops
    holding every whole number (the largest sum checked is about 25 million)."""
    if not values:
        return float('nan')
    c = f32(f32(sum(biex_channel(table, v) for v in values)) / f32(len(values)))
    j = min(int(math.floor(c)), len(table) - 2)
    return flowjo_stored(f32(table[j] + (c - j) * (table[j + 1] - table[j])))


_STORED_DIGITS = 16        # significant digits FlowJo keeps from 100,000 up


def _decimal_digits(value):
    """For a single-precision value of 100,000 or more: the 16 decimal digits FlowJo
    makes of it, as a whole number, and the power of ten of the last one."""
    e = 5
    while e < 38 and value >= f32(float('1e%d' % (e + 1))):
        e += 1
    m = f32(value / f32(float('1e%d' % e)))            # the mantissa, 1 <= m < 10, in single precision
    digits = 0
    for _ in range(_STORED_DIGITS):
        d = int(m)
        digits = digits * 10 + d
        m = f32((m - d) * 10.0)                        # single precision: this is where digits go astray
    if m > 5.0 or (m == 5.0 and digits % 2):           # round on what is left, ties to even
        digits += 1
    return digits, e - (_STORED_DIGITS - 1)


def flowjo_stored(value):
    """The number FlowJo 10.10.1 keeps for a single-precision statistic `value`.

    Below 100,000 it is the value itself. From 100,000 up, FlowJo's workspace holds
    16 significant decimal digits that are not the value's own: they are what comes
    out of dividing by the power of ten in single precision and then taking digits
    off one at a time, again in single precision (d = int(m); m = (m - d) * 10).
    232107.5 is stored as 232107.4962615967, and FlowJo's table export shows that
    statistic as 232107, not 232108. Returns the double nearest those digits.

    Checked on the 48 stored geometric means from 100,000 to 904,453, all of which
    it reproduces. Not checked: 1,000,000 and above (taken to divide by the value's
    own power of ten), negative values (taken to mirror), the rounding of a tie in
    the last digit, and any statistic other than the geometric mean."""
    a = abs(value)
    if not 1e5 <= a < math.inf:
        return value
    digits, exponent = _decimal_digits(a)
    return math.copysign(float('%de%d' % (digits, exponent)), value)


def flowjo_stored_text(value):
    """The text FlowJo 10.10.1 writes in a .wsp for a single-precision statistic.
    Below 100,000: the value to 9 decimals, ties to even, without trailing zeros.
    From 100,000 up: the 16 digits of flowjo_stored. `value` is the single-precision
    number, not the result of flowjo_stored."""
    a = abs(value)
    if a < 1e5:
        text = format(Decimal(a).quantize(Decimal('1e-9'), rounding=ROUND_HALF_EVEN), 'f')
    else:
        digits, exponent = _decimal_digits(a)
        text = str(digits) + '0' * max(exponent, 0)
        if exponent < 0:
            text = text[:exponent] + '.' + text[exponent:]
    if '.' in text:
        text = text.rstrip('0').rstrip('.')
    return ('-' if value < 0 else '') + text


# ------------------------------------------------------------- integer polygon
def in_flowjo_polygon(px, py, vx, vy):
    """FlowJo's membership test for integer point (px, py) and an integer polygon.
    Strictly inside (even-odd) is in, strictly outside is out. A point exactly on an
    edge is in when FlowJo's on-edge test holds for an edge A -> B (consecutive
    vertices in stored order) whose bounding box contains the point. The test is in
    IEEE double precision, anchored on B, in exactly this order of operations:
        B.y + (px - B.x) / (A.x - B.x) * (A.y - B.y) == py      (px == A.x if vertical)
    It fails for a few lattice points of a slanted edge, by one rounding step, and
    FlowJo leaves those events out: on the edge (93, 38) -> (135, 206) the points
    (108, 98) and (112, 114) are out, the other 41 are in."""
    n = len(vx)
    inside = on_edge = kept = False
    for i in range(n):
        ax, ay = vx[i], vy[i]
        bx, by = vx[(i + 1) % n], vy[(i + 1) % n]
        cross = (bx - ax) * (py - ay) - (by - ay) * (px - ax)
        if min(ax, bx) <= px <= max(ax, bx) and min(ay, by) <= py <= max(ay, by):
            if cross == 0:
                on_edge = True
            if ax == bx:
                kept = kept or px == ax
            else:
                kept = kept or float(by) + (float(px) - float(bx)) / (float(ax) - float(bx)) * (float(ay) - float(by)) == float(py)
        if (ay > py) != (by > py):
            # edge crosses the horizontal line through the point; is the crossing to the right?
            if (cross > 0) == (by > ay):
                inside = not inside
    return (inside and not on_edge) or kept


def polygon_gate(xs, ys, vertices, axis_x, axis_y):
    """Membership list for events (xs[i], ys[i]) in a FlowJo polygon gate.
    vertices: [(x, y), ...] in data units as stored in the .wsp
    (for ZE5/YETI files data units are raw / 10000, FlowJo's own scaling)."""
    vx = [axis_x.bin(v[0], clamp=False) for v in vertices]
    vy = [axis_y.bin(v[1], clamp=False) for v in vertices]
    return [in_flowjo_polygon(axis_x.bin(x), axis_y.bin(y), vx, vy) for x, y in zip(xs, ys)]
