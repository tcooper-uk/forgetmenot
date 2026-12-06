/// The number of power iterations for each principal component.
const ITERATIONS: usize = 100;

/// A flat view of high-dimensional vectors. It keeps the two directions with
/// the most variance, so notes with a similar meaning land near each other.
pub struct Projection {
    mean: Vec<f32>,
    axes: [Vec<f32>; 2],
}

impl Projection {
    /// Finds the two principal components of the vectors.
    pub fn fit(vectors: &[&[f32]]) -> Self {
        let dimensions = vectors.first().map_or(0, |vector| vector.len());
        let mut mean = vec![0.0; dimensions];
        for vector in vectors {
            for (total, value) in mean.iter_mut().zip(*vector) {
                *total += value / vectors.len() as f32;
            }
        }
        let centered: Vec<Vec<f32>> = vectors
            .iter()
            .map(|vector| vector.iter().zip(&mean).map(|(v, m)| v - m).collect())
            .collect();

        let first = principal_axis(&centered, &[]);
        let second = principal_axis(&centered, &[&first]);
        Self {
            mean,
            axes: [first, second],
        }
    }

    /// Returns the position of a vector in the plane.
    pub fn apply(&self, vector: &[f32]) -> [f32; 2] {
        self.axes.each_ref().map(|axis| {
            vector
                .iter()
                .zip(&self.mean)
                .zip(axis)
                .map(|((v, m), a)| (v - m) * a)
                .sum()
        })
    }
}

/// Finds the direction of most variance that is orthogonal to `others`.
/// The start vector is fixed, so the same data gives the same axis. The axis
/// stays zero when the data has no variance in that direction.
fn principal_axis(centered: &[Vec<f32>], others: &[&Vec<f32>]) -> Vec<f32> {
    let dimensions = centered.first().map_or(0, Vec::len);
    let mut axis: Vec<f32> = (0..dimensions)
        .map(|index| 1.0 + (index % 7) as f32)
        .collect();
    for _ in 0..ITERATIONS {
        remove_components(&mut axis, others);
        // Multiply by the covariance matrix without building it.
        let mut next = vec![0.0; dimensions];
        for row in centered {
            let weight = dot(row, &axis);
            for (total, value) in next.iter_mut().zip(row) {
                *total += weight * value;
            }
        }
        remove_components(&mut next, others);
        let norm = dot(&next, &next).sqrt();
        if !norm.is_finite() || norm < 1e-12 {
            return vec![0.0; dimensions];
        }
        axis = next.into_iter().map(|value| value / norm).collect();
    }
    axis
}

fn remove_components(vector: &mut [f32], others: &[&Vec<f32>]) {
    for other in others {
        let overlap = dot(vector, other);
        for (value, component) in vector.iter_mut().zip(other.iter()) {
            *value -= overlap * component;
        }
    }
}

fn dot(left: &[f32], right: &[f32]) -> f32 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(vectors: &[Vec<f32>]) -> Projection {
        let views: Vec<&[f32]> = vectors.iter().map(Vec::as_slice).collect();
        Projection::fit(&views)
    }

    #[test]
    fn first_axis_follows_the_widest_spread() {
        // The points vary a lot on the second coordinate and a little on the first.
        let vectors = [[0.0, -10.0, 0.0], [0.1, 0.0, 0.0], [0.0, 10.0, 0.0]].map(Vec::from);
        let projection = fit(&vectors);
        let [low, _] = projection.apply(&vectors[0]);
        let [middle, _] = projection.apply(&vectors[1]);
        let [high, _] = projection.apply(&vectors[2]);
        assert!((high - low).abs() > 19.0);
        assert!(middle.abs() < 1.0);
    }

    #[test]
    fn axes_are_orthogonal_and_have_unit_length() {
        let vectors: Vec<Vec<f32>> = (0..20)
            .map(|i| (0..8).map(|j| ((i * 7 + j * 3) % 11) as f32).collect())
            .collect();
        let projection = fit(&vectors);
        let [first, second] = &projection.axes;
        assert!((dot(first, first) - 1.0).abs() < 1e-3);
        assert!((dot(second, second) - 1.0).abs() < 1e-3);
        assert!(dot(first, second).abs() < 1e-3);
    }

    #[test]
    fn the_same_data_gives_the_same_positions() {
        let vectors = [[1.0, 0.0, 2.0], [0.0, 3.0, 1.0], [2.0, 1.0, 0.0]].map(Vec::from);
        let first = fit(&vectors).apply(&vectors[0]);
        let second = fit(&vectors).apply(&vectors[0]);
        assert_eq!(first, second);
    }

    #[test]
    fn small_inputs_give_finite_positions() {
        assert_eq!(fit(&[]).apply(&[]), [0.0, 0.0]);
        let one = [vec![1.0, 2.0, 3.0]];
        assert_eq!(fit(&one).apply(&one[0]), [0.0, 0.0]);
        let same = [vec![1.0, 2.0], vec![1.0, 2.0]];
        assert_eq!(fit(&same).apply(&same[0]), [0.0, 0.0]);
    }
}
