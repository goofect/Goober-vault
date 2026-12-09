/** Converts relative child weights to pixel sizes for a Dockview split. */
export function splitSizes(weights: readonly number[], availableSize: number): number[] {
  if (!Number.isFinite(availableSize) || availableSize < 0) {
    throw new RangeError("The available split size must be a finite non-negative number.");
  }
  const normalized = normalizeWeights(weights);

  let assigned = 0;
  let lastPositive = -1;
  for (let index = 0; index < weights.length; index++) {
    if (weights[index] > 0) lastPositive = index;
  }

  return normalized.map((weight, index) => {
    if (weight === 0) return 0;
    if (index === lastPositive) return availableSize - assigned;
    const size = weight * availableSize;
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
  const largestWeight = weights.reduce((largest, weight) => Math.max(largest, weight), 0);
  if (largestWeight <= 0) {
    throw new RangeError("A split needs at least one positive child weight.");
  }
  const scaled = weights.map((weight) => weight / largestWeight);
  const totalWeight = scaled.reduce((sum, weight) => sum + weight, 0);

  let assigned = 0;
  let lastPositive = -1;
  for (let index = 0; index < weights.length; index++) {
    if (weights[index] > 0) lastPositive = index;
  }
  return weights.map((weight, index) => {
    if (weight === 0) return 0;
    if (index === lastPositive) return 1 - assigned;
    const normalized = scaled[index] / totalWeight;
    assigned += normalized;
    return normalized;
  });
}

/** Resolves invalid layout children from their siblings, then normalizes the split. */
export function resolveSplitWeights(weights: readonly (number | null)[]): number[] {
  if (weights.length === 0) return [];
  if (weights.length === 1) return [1];

  const isValid = (weight: number | null): weight is number =>
    typeof weight === "number" && Number.isFinite(weight) && weight > 0;
  const valid = weights.filter(isValid);
  if (valid.length === 0) return normalizeWeights(weights.map(() => 1));

  let mean = 0;
  for (const [index, weight] of valid.entries()) {
    mean += (weight - mean) / (index + 1);
  }
  return normalizeWeights(weights.map((weight) => isValid(weight) ? weight : mean));
}
