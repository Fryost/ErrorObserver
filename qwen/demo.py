import argparse
import shutil
import subprocess
import sys

import qwen_model
from qwen_model import PROJECT

import train_qwen

LINE = "-" * 60


def solver_answer(error):
	program = shutil.which("errorobserver")
	if program is None:
		return "errorobserver is not installed; skipping the rule-based solver."
	try:
		result = subprocess.run([program], input=error, capture_output=True, text=True, timeout=120)
	except Exception as problem:
		return "errorobserver failed: " + str(problem)
	return result.stdout.strip()


def show_fixes(models, error):
	print(LINE)
	print("Rule-based solver (main approach):")
	print(solver_answer(error))
	if "fix" not in models:
		return
	print(LINE)
	print("Qwen3.5-0.8B fix model (separate approach):")
	model, tokenizer, target = models["fix"]
	results = [result for result in train_qwen.suggest_fixes(model, tokenizer, target, error) if result["passed"]][:train_qwen.SHOWN]
	if not results:
		print("No checked fix found.")
	for number, result in enumerate(results, 1):
		print(f"{number}.")
		for command in result["commands"]:
			print("  " + command)
		for warning in result["warnings"]:
			print("  Warning: " + warning)


def show_translation(models, request, confident, possible):
	print(LINE)
	if "bash" not in models:
		print("The Qwen Bash model is not installed.")
		return
	model, tokenizer, target = models["bash"]
	result = train_qwen.translate(model, tokenizer, target, request, confident, possible)
	if result["level"] == "none":
		print("No confident translation.")
		return
	if result["level"] == "possible":
		print("Possible translation (low confidence):")
	for command in result["commands"]:
		print("$", command)


def read_error():
	print("Paste the error, then an empty line:")
	lines = []
	for line in sys.stdin:
		if line.strip() == "":
			break
		lines.append(line.rstrip("\n"))
	return "\n".join(lines)


def main():
	parser = argparse.ArgumentParser(description="Demo of the Qwen3.5-0.8B segment next to the main solver")
	parser.add_argument("--bash-model", default=str(train_qwen.DEFAULT_DIRS["bash"]))
	parser.add_argument("--fix-model", default=str(train_qwen.DEFAULT_DIRS["fix"]))
	parser.add_argument("--confident", type=float, default=-0.05)
	parser.add_argument("--possible", type=float, default=-0.15)
	arguments = parser.parse_args()

	models = {}
	for task, folder in [("bash", arguments.bash_model), ("fix", arguments.fix_model)]:
		try:
			model, tokenizer, target, _ = qwen_model.load_trained(folder)
			models[task] = (model, tokenizer, target)
			print("Loaded", task, "model from", folder, "on", target)
		except Exception as problem:
			print("Could not load the", task, "model from", folder, "-", problem)

	while True:
		print(LINE)
		choice = input("1 = fix an error, 2 = English to Bash, q = quit: ").strip().lower()
		if choice == "1":
			error = read_error()
			if error.strip():
				show_fixes(models, error)
		elif choice == "2":
			request = input("Request: ").strip()
			if request:
				show_translation(models, request, arguments.confident, arguments.possible)
		elif choice in ("q", "quit", "exit"):
			break


if __name__ == "__main__":
	main()
