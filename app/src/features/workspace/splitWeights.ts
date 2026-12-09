/** Converts relative child weights to pixel sizes for a Dockview split. */
export function splitSizes(weights: readonly number[], availableSize: number): number[] {
  if (weights.length < 2) throw new RangeError("A split needs at least two child weights.");
  if (!Number.isFinite(availableSize) || availableSize < 0) {
    throw new RangeError("The available split size must be a finite non-negative number.");
  }
  if (weights.some((weight) => !Number.isFinite(weight) || weight < 0)) {
    throw new RangeError("Split weights must be finite non-negative numbers.");
  }

  const totalWeight = weights.reduce((sum, weight) => sum + weight, 0);
  if (!Number.isFinite(totalWeight) || totalWeight <= 0) {
    throw new RangeError("A split needs at least one positive child weight.");
  }

  let assigned = 0;
  let lastPositive = -1;
  for (let index = 0; index < weights.length; index++) {
    if (weights[index] > 0) lastPositive = index;
  }

  return weights.map((weight, index) => {
    if (weight === 0) return 0;
    if (index === lastPositive) return availableSize - assigned;
    const size = (weight / totalWeight) * availableSize;
    assigned += size;
    return size;
  });
}

/** Returns normalized weights without changing their order or mutating the input. */
export function normalizeWeights(weights: readonly number[]): number[] {
  if (weights.length < 2) throw new RangeError("A split needs at least two child weights.");
  if (weights.some((weight) => !Number.isFinite(weight) || weight < 0)) {
    throw new RangeError("Split weights must be finite non-negative numbers.");
  }
  const totalWeight = weights.reduce((sum, weight) => sum + weight, 0);
  if (!Number.isFinite(totalWeight) || totalWeight <= 0) {
    throw new RangeError("A split needs at least one positive child weight.");
  }

  let assigned = 0;
  let lastPositive = -1;
  for (let index = 0; index < weights.length; index++) {
    if (weights[index] > 0) lastPositive = index;
  }
  return weights.map((weight, index) => {
    if (weight === 0) return 0;
    if (index === lastPositive) return 1 - assigned;
    const normalized = weight / totalWeight;
    assigned += normalized;
    return normalized;
  });
}
